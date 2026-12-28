//! What runs on the other machine: finding out what it is, installing the server, starting it,
//! stopping it and removing it.
//!
//! Everything lives under `~/.vanish`: `server/versions/<version>/vanish-server` and `ssh/` (the
//! running server's socket, pid, log and lock). One data folder takes one server, so there is one
//! per account on a host.
//!
//! What Claude needs is much bigger than the server. It is sent only when the caller asks for it,
//! to `claude/` beside the program.
//!
//! A server started here listens on `ssh/server.sock` only. A TCP port on 127.0.0.1 would let
//! every account and service of a shared host control it, since there is no sign-in.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use crate::askpass::Secrets;
use crate::deployment::{Part, Payload};
use crate::error::SshError;
use crate::ssh::{Input, Ssh};
use crate::target::SshTarget;

/// `sun_path` holds 108 bytes, the last of them a NUL.
const MAX_SOCKET_PATH: usize = 107;
/// Tenths of a second a new server has to start listening.
const START_TICKS: u32 = 600;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    LinuxX64,
    LinuxArm64,
}

/// The server builds that can be installed, all of one version. `claude.tar.zst` beside one of them
/// is what Claude needs on that platform.
#[derive(Debug, Clone)]
pub struct ServerBinaries {
    /// An exact version such as `1.2.3`; it names a folder on the host.
    pub version: String,
    pub linux_x64: Option<PathBuf>,
    pub linux_arm64: Option<PathBuf>,
}

/// How what Claude needs stands on a host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaudeFiles {
    /// There already.
    Present,
    /// Sent now. The server found none when it started.
    Sent,
    /// This Linux cannot run them; its server says why.
    Unsupported,
    /// This app has none, or the server there is not one of its own of this version.
    NotOurs,
}

#[derive(Debug, Clone)]
pub struct ServerInstall {
    pub binaries: ServerBinaries,
    /// 32 hex digits that identify this installation of the app and outlive restarts. A server that
    /// another installation started is neither replaced nor stopped.
    pub launcher_id: Option<String>,
}

impl ServerInstall {
    pub(crate) fn check(&self) -> Result<(), SshError> {
        let version = &self.binaries.version;
        if semver::Version::parse(version).is_err() {
            return Err(SshError::InvalidInput(format!(
                "'{version}' is not an exact version and cannot name a server folder."
            )));
        }
        let hex = |id: &String| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit());
        if self.launcher_id.as_ref().is_some_and(|id| !hex(id)) {
            return Err(SshError::InvalidInput(
                "The launcher id must be 32 hex digits.".to_owned(),
            ));
        }
        Ok(())
    }

    fn launcher(&self) -> &str {
        self.launcher_id.as_deref().unwrap_or("-")
    }
}

/// Where on the host the server listens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Endpoint {
    /// The absolute path of the Unix socket of a server started over SSH.
    Socket(String),
    /// The port on 127.0.0.1 of a server somebody else runs there.
    Port(u16),
}

/// The server running on a host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteServer {
    pub endpoint: Endpoint,
    pub version: Option<String>,
}

impl RemoteServer {
    /// Started over SSH. Otherwise somebody else runs it there and it is left alone.
    #[must_use]
    pub fn managed(&self) -> bool {
        matches!(self.endpoint, Endpoint::Socket(_))
    }
}

/// What a connection test found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probe {
    pub platform: Platform,
    pub server: Option<RemoteServer>,
    /// The version whose program lies there, running or not. None for a server that somebody else
    /// runs there.
    pub installed: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stopped {
    Stopped,
    NotRunning,
    /// Another installation of the app started it; it keeps running.
    StartedElsewhere,
    /// The server there was not started over SSH; it keeps running.
    External,
}

const COMMON: &str = r#"set -eu
root="${HOME:?}/.vanish"
st="$root/ssh"
sock="$st/server.sock"
say() { printf '\n@vanish %s=%s\n' "$1" "$2"; }
fail() { printf '%s\n' "$1" >&2; exit 1; }
rd() { cat "$st/$1" 2>/dev/null || true; }
alive() { [ -n "$1" ] && kill -0 "$1" 2>/dev/null && ! grep -q '^State:[[:space:]]*[ZX]' "/proc/$1/status" 2>/dev/null; }
ours() { alive "$1" && tr '\0' '\n' < "/proc/$1/cmdline" 2>/dev/null | grep -qxF -- "$2"; }
bound() { S="$sock" awk '$4=="00010000" && substr($0, length($0) - length(ENVIRON["S"])) == " " ENVIRON["S"] {f=1} END {exit !f}' /proc/net/unix 2>/dev/null; }
listening() { cat /proc/net/tcp /proc/net/tcp6 2>/dev/null | awk -v p="$(printf ':%04X' "$1")" -v u="$(id -u)" '$4=="0A" && substr($2,length($2)-4)==p && $8==u {f=1} END {exit !f}'; }
managed() { mpid=$(rd pid); [ -n "$mpid" ] && ours "$mpid" "$(rd bin)"; }
field() { sed -n "s/.*\"$1\"[[:space:]]*:[[:space:]]*\"\{0,1\}\([0-9A-Za-z.+-]*\).*/\1/p" "$root/userdata/server-runtime.json" 2>/dev/null | head -n 1; }
external() {
  ep=$(field pid); eport=$(field port); ever=$(field serverVersion)
  alive "$ep" && [ -n "$eport" ] && listening "$eport"
}
forget() { rm -f "$st/pid" "$st/bin" "$st/version" "$st/sha"; }
stop_server() {
  kill "$1" 2>/dev/null || true
  i=0
  while ours "$1" "$2" && [ "$i" -lt 100 ]; do sleep 0.1; i=$((i + 1)); done
  ! ours "$1" "$2"
}
lock() {
  exec 9>>"$st/lock"
  flock -w 120 9 || fail "Another Vanish launch has held $st/lock for too long."
  trap 'exit 1' HUP INT PIPE TERM
}
"#;

/// Arguments: version.
const PROBE: &str = r#"say os "$(uname -s)"
say arch "$(uname -m)"
say socket "$sock"
missing=""
for tool in awk cat flock grep head id nohup sed sha256sum sleep tr; do
  command -v "$tool" >/dev/null 2>&1 || missing="$missing $tool"
done
say missing "$missing"
[ -z "$missing" ] || exit 0
file="$root/server/versions/$1/vanish-server"
for there in "$root/server/versions"/*/vanish-server "$file"; do
  if [ -x "$there" ]; then there=${there%/*}; say there "${there##*/}"; fi
done
if [ -x "$file" ] && sum=$(sha256sum < "$file" 2>/dev/null); then say installed "${sum%% *}"; fi
say claude "$(cat "${file%/*}/claude/.archive-sha256" 2>/dev/null || true)"
if [ -e /lib64/ld-linux-x86-64.so.2 ] || [ -e /lib/ld-linux-aarch64.so.1 ]; then say glibc yes; fi
if managed; then
  say running "$mpid"
  say version "$(rd version)"
  say sha "$(rd sha)"
  say launcher "$(rd launcher)"
elif external; then
  say external "$eport"
  say version "$ever"
fi
"#;

/// Arguments: version, sha, launcher, pid to replace, start ticks. A server that is to be replaced
/// ends when none of its agents works, at once in the usual case. Until then it is used as it is,
/// and the connection after its end starts the new one. One that does not know the request is
/// stopped.
const START: &str = r#"mkdir -p "$st"
chmod 700 "$st"
lock
bin="$root/server/versions/$1/vanish-server"
report() { say kind "$1"; say version "$2"; }
if managed; then
  if [ "$mpid" = "$4" ]; then
    if [ -x "$bin" ] && "$bin" end-when-idle "$sock" 9>&- </dev/null >/dev/null 2>&1; then
      i=0
      while ours "$mpid" "$(rd bin)" && [ "$i" -lt 20 ]; do sleep 0.1; i=$((i + 1)); done
      if ours "$mpid" "$(rd bin)"; then report managed "$(rd version)"; exit 0; fi
    fi
    stop_server "$mpid" "$(rd bin)" || fail "The previous Vanish server (PID $mpid) did not stop. Retry once it has exited."
    forget
  else
    i=0
    while ! bound; do
      alive "$mpid" && [ "$i" -lt "$5" ] || fail "The Vanish server (PID $mpid) is running but does not listen on $sock. It was left running."
      sleep 0.1; i=$((i + 1))
    done
    if [ "$3" != - ] && [ -z "$(rd launcher)" ]; then printf '%s\n' "$3" > "$st/launcher"; fi
    report managed "$(rd version)"
    exit 0
  fi
fi
if external; then say port "$eport"; report external "$ever"; exit 0; fi
if [ ! -x "$bin" ]; then say need binary; exit 0; fi
forget
if bound; then fail "A program that Vanish did not record already listens on $sock. Stop it and try again."; fi
log="$st/server.log"
rm -f "$log"
(umask 077; : > "$log")
cd "$HOME"
detach=""
if command -v setsid >/dev/null 2>&1; then detach=setsid; fi
nohup $detach "$bin" serve --socket "$sock" --base-dir "$root" 9>&- >>"$log" 2>&1 </dev/null &
pid=$!
printf '%s\n' "$pid" > "$st/pid"
printf '%s\n' "$bin" > "$st/bin"
printf '%s\n' "$1" > "$st/version"
printf '%s\n' "$2" > "$st/sha"
if [ "$3" != - ]; then printf '%s\n' "$3" > "$st/launcher"; else rm -f "$st/launcher"; fi
i=0
while ! bound; do
  if ! alive "$pid" || [ "$i" -ge "$5" ]; then
    printf 'Remote Vanish server did not become ready on %s.\n' "$sock" >&2
    if [ -s "$log" ]; then tail -n 80 "$log" >&2 || true; else printf 'It wrote nothing to %s.\n' "$log" >&2; fi
    kill "$pid" 2>/dev/null || true
    forget
    exit 1
  fi
  sleep 0.1; i=$((i + 1))
done
new="${bin%/*}"
for old in "$root/server/versions"/*; do
  [ "$old" != "$new" ] || continue
  if [ -d "$old/claude" ] && [ ! -d "$new/claude" ]; then mv "$old/claude" "$new/claude" || true; fi
  rm -rf "$old" || true
done
report managed "$1"
"#;

/// Arguments: launcher, `stop` or `remove`.
const STOP: &str = r#"if [ -d "$st" ]; then lock; fi
outcome=none
if managed; then
  recorded=$(rd launcher)
  if [ "$1" != - ] && [ -n "$recorded" ] && [ "$recorded" != "$1" ]; then say stopped foreign; exit 0; fi
  stop_server "$mpid" "$(rd bin)" || fail "Remote Vanish server with PID $mpid did not stop within 10 seconds."
  outcome=yes
  rm -f "$st/launcher"
elif external; then
  outcome=external
fi
forget
if [ "$2" = remove ]; then rm -rf "$root/server" "$st"; fi
say stopped "$outcome"
"#;

/// Carries connections to the server that runs there, whichever version it is.
const RELAY: &str = r#"if managed; then exec "$(rd bin)" relay "$sock"; fi
if external; then exec "/proc/$ep/exe" relay "$eport"; fi
fail "The Vanish server has ended."
"#;

pub(crate) fn relay() -> String {
    format!("{COMMON}{RELAY}")
}

const LOG_TAIL: &str = r#"tail -n 80 "$st/server.log" 2>/dev/null || true
"#;

/// The script goes to `sh -s` on stdin, as one group so it is read whole before it runs. Shells
/// known to take `-l -c` read their own login profiles first, so the server gets the user's `PATH`.
fn login_shell(args: &[&str]) -> Vec<String> {
    let args = if args.is_empty() {
        String::new()
    } else {
        format!(" -- {}", args.join(" "))
    };
    vec![
        "sh".to_owned(),
        "-c".to_owned(),
        format!(
            r#"'case "${{SHELL##*/}}" in bash|zsh|ksh|fish|nu) exec "$SHELL" -l -c "exec sh -s{args}" ;; *) exec sh -l -s{args} ;; esac'"#
        ),
    ]
}

/// One line with no single quote or backslash, so any login shell passes it through. Arguments:
/// version, sha. Standard input: the program.
const UPLOAD: &str = r#"set -e; umask 077; d="${HOME:?}/.vanish/server/versions/$1"; mkdir -p "$d"; t="$d/.upload.$$"; c() { rm -f "$t"; }; trap c EXIT; trap "exit 1" HUP INT PIPE TERM; cat > "$t"; h=$(sha256sum < "$t"); [ "${h%% *}" = "$2" ] || { echo "The uploaded server does not match its checksum. Try again." >&2; exit 1; }; chmod 700 "$t"; out=$("$t" --version </dev/null 2>&1) || { echo "The server program does not run on this host. $out" >&2; exit 1; }; [ "$pinned" = no ] || [ "$out" = "$1" ] || { echo "This server has version $out, expected $1." >&2; exit 1; }; mv -f "$t" "$d/vanish-server""#;

/// As `UPLOAD`. Arguments: version, sha. Standard input: the archive.
const SEND_CLAUDE: &str =
    r#"exec "${HOME:?}/.vanish/server/versions/$1/vanish-server" install-claude "$2""#;

/// The lines a script reports, apart from whatever login profiles print.
struct Report(HashMap<String, String>);

impl Report {
    fn parse(output: &str) -> Self {
        Self(
            output
                .lines()
                .filter_map(|line| line.trim().split_once("@vanish ")?.1.split_once('='))
                .map(|(key, value)| (key.to_owned(), value.trim().to_owned()))
                .collect(),
        )
    }

    fn get(&self, key: &str) -> Option<&str> {
        self.0
            .get(key)
            .map(String::as_str)
            .filter(|value| !value.is_empty())
    }

    fn socket(&self) -> Result<Endpoint, SshError> {
        self.get("socket")
            .map(|path| Endpoint::Socket(path.to_owned()))
            .ok_or_else(|| SshError::Remote("SSH probe returned no socket path.".to_owned()))
    }

    fn port(&self, key: &str) -> Result<Endpoint, SshError> {
        self.get(key)
            .and_then(|port| port.parse().ok())
            .map(Endpoint::Port)
            .ok_or_else(|| SshError::Remote("SSH launch returned no remote port.".to_owned()))
    }

    fn server(&self, endpoint: Endpoint) -> RemoteServer {
        RemoteServer {
            endpoint,
            version: self.get("version").map(str::to_owned),
        }
    }
}

/// Whether `ssh` can forward to the socket the server would listen on. There is no falling back to
/// a port.
fn usable_socket(path: Option<&str>) -> Result<(), SshError> {
    let Some(path) = path else {
        return Err(SshError::Remote(
            "SSH probe returned no socket path.".to_owned(),
        ));
    };
    let why = if path.len() > MAX_SOCKET_PATH {
        format!(
            "it is {} bytes long and a Unix socket path can have at most {MAX_SOCKET_PATH}",
            path.len()
        )
    } else if path.contains("${") {
        "ssh would read the `${` in it as a variable".to_owned()
    } else if path.contains(char::REPLACEMENT_CHARACTER) {
        "it is not valid UTF-8".to_owned()
    } else {
        return Ok(());
    };
    Err(SshError::UnsupportedPlatform(format!(
        "Vanish cannot use this account. Its server would listen on {path}, but {why}. Use an account with a shorter and plainer home folder."
    )))
}

/// One host, and what is needed to run scripts on it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Host<'a> {
    pub(crate) ssh: &'a Ssh,
    pub(crate) target: &'a SshTarget,
    pub(crate) secrets: &'a Secrets,
}

impl Host<'_> {
    async fn script(&self, body: &str, args: &[&str], limit: Duration) -> Result<Report, SshError> {
        let output = self
            .ssh
            .run(
                self.target,
                self.secrets,
                &[],
                &login_shell(args),
                Some(Input::Text(format!("{{\n{COMMON}{body}exit 0\n}}\n"))),
                limit,
            )
            .await?;
        Ok(Report::parse(&output))
    }

    /// Whether a server runs there, started over SSH or by somebody else.
    pub(crate) async fn runs(&self, version: &str) -> Result<bool, SshError> {
        let (_, report) = self.look(version).await?;
        Ok(report.get("running").or(report.get("external")).is_some())
    }

    async fn look(&self, version: &str) -> Result<(Platform, Report), SshError> {
        let report = self
            .script(PROBE, &[version], self.ssh.options.timeouts.command)
            .await
            .map_err(|error| {
                // A Windows host has no `sh`; say so rather than quoting its shell.
                match error {
                    SshError::Remote(text) if text.contains("is not recognized") => {
                        SshError::UnsupportedPlatform(format!(
                            "Only Linux x64 and arm64 hosts are supported.\n\n{text}"
                        ))
                    }
                    other => other,
                }
            })?;
        let os = report.get("os").unwrap_or("unknown");
        let arch = report.get("arch").unwrap_or("unknown");
        let platform = match (os, arch) {
            ("Linux", "x86_64" | "amd64") => Platform::LinuxX64,
            ("Linux", "aarch64" | "arm64") => Platform::LinuxArm64,
            _ => {
                return Err(SshError::UnsupportedPlatform(format!(
                    "Remote host {os} {arch} has no Vanish server. Linux x64 and arm64 are supported."
                )));
            }
        };
        if let Some(missing) = report.get("missing") {
            return Err(SshError::Remote(format!(
                "Remote host is missing these programs: {missing}. Install them and try again."
            )));
        }
        // A server somebody else runs there needs no socket.
        if report.get("external").is_none() {
            usable_socket(report.get("socket"))?;
        }
        Ok((platform, report))
    }

    pub(crate) async fn probe(&self, version: &str) -> Result<Probe, SshError> {
        let (platform, report) = self.look(version).await?;
        let server = if report.get("running").is_some() {
            Some(report.server(report.socket()?))
        } else if report.get("external").is_some() {
            Some(report.server(report.port("external")?))
        } else {
            None
        };
        Ok(Probe {
            platform,
            server,
            installed: report.get("there").map(str::to_owned),
        })
    }

    /// Installs or updates the server as needed, starts it unless one runs, and says where it is.
    pub(crate) async fn ensure_server(
        &self,
        install: &ServerInstall,
    ) -> Result<RemoteServer, SshError> {
        let version = install.binaries.version.as_str();
        let (platform, report) = self.look(version).await?;
        let external = report.get("external").is_some() && report.get("running").is_none();
        let local = self
            .ssh
            .options
            .payload(&install.binaries, platform, Part::Server)
            .await?;
        let sha = local.as_ref().map_or("-", |file| file.sha.as_str());

        // A running server is replaced only by a newer version, or another build of the same one,
        // and only by the installation that started it. An older one would not read its database.
        let foreign = matches!(
            (report.get("launcher"), install.launcher_id.as_deref()),
            (Some(recorded), Some(own)) if recorded != own
        );
        let outdated = report.get("running").is_some()
            && match report
                .get("version")
                .map(semver::Version::parse)
                .zip(semver::Version::parse(version).ok())
            {
                Some((Ok(running), ours)) => match ours.cmp_precedence(&running) {
                    std::cmp::Ordering::Greater => true,
                    std::cmp::Ordering::Equal => report.get("sha") != Some(sha),
                    std::cmp::Ordering::Less => false,
                },
                _ => true,
            };
        let replace = outdated && !foreign && local.is_some();
        let needs_binary = !external
            && (replace || report.get("running").is_none())
            && report.get("installed") != Some(sha);
        if needs_binary && let Err(error) = self.upload(platform, local.as_ref(), version).await {
            if replace && matches!(error, SshError::MissingServerBinary(_)) {
                // This computer may have no internet today. An existing server still works.
                tracing::warn!(%error, "using the server already running");
                return Ok(report.server(report.socket()?));
            }
            return Err(error);
        }

        let replace_pid = match report.get("running") {
            Some(pid) if replace => pid,
            _ => "-",
        };
        let launch = self.ssh.options.timeouts.launch;
        let ticks = START_TICKS.to_string();
        let args = [version, sha, install.launcher(), replace_pid, &ticks];
        let mut started = self.script(START, &args, launch).await?;
        // The server the probe saw has gone, so its program has to be sent after all.
        if started.get("need").is_some() {
            self.upload(platform, local.as_ref(), version).await?;
            started = self.script(START, &args, launch).await?;
        }
        let endpoint = match started.get("kind") {
            // The script that started it reports no path of its own: it is the probed one.
            Some("managed") => report.socket()?,
            Some("external") => started.port("port")?,
            _ => {
                return Err(SshError::Remote(
                    "SSH launch returned unparseable output.".to_owned(),
                ));
            }
        };
        Ok(started.server(endpoint))
    }

    /// Sends what Claude needs unless it is there. `sending` is called before it takes long.
    pub(crate) async fn ensure_claude(
        &self,
        install: &ServerInstall,
        sending: impl FnOnce(),
    ) -> Result<ClaudeFiles, SshError> {
        let version = install.binaries.version.as_str();
        let (platform, report) = self.look(version).await?;
        if report.get("running").is_none() || report.get("version") != Some(version) {
            return Ok(ClaudeFiles::NotOurs);
        }
        let Some(archive) = self
            .ssh
            .options
            .payload(&install.binaries, platform, Part::Claude)
            .await?
        else {
            return Ok(ClaudeFiles::NotOurs);
        };
        if report.get("glibc").is_none() {
            return Ok(ClaudeFiles::Unsupported);
        }
        if report.get("claude") == Some(archive.sha.as_str()) {
            return Ok(ClaudeFiles::Present);
        }
        sending();
        let path = archive.ready(version, platform).await?;
        let command = [
            "sh".to_owned(),
            "-c".to_owned(),
            format!("'{SEND_CLAUDE}'"),
            "sh".to_owned(),
            version.to_owned(),
            archive.sha,
        ];
        tracing::info!(host = %self.target.destination(), "sending what Claude needs over SSH");
        self.ssh
            .run(
                self.target,
                self.secrets,
                &[],
                &command,
                Some(Input::File(path)),
                self.ssh.options.timeouts.upload,
            )
            .await?;
        Ok(ClaudeFiles::Sent)
    }

    /// The Update button can stop a busy server. Do not stop it for a download that could fail.
    pub(crate) async fn prepare_update(&self, install: &ServerInstall) -> Result<(), SshError> {
        let version = install.binaries.version.as_str();
        let (platform, report) = self.look(version).await?;
        if report.get("external").is_some()
            || matches!(
                (report.get("launcher"), install.launcher_id.as_deref()),
                (Some(recorded), Some(own)) if recorded != own
            )
        {
            return Err(SshError::Remote(
                "Another installation started this server.".to_owned(),
            ));
        }
        if let (Some(running), Ok(ours)) = (
            report
                .get("version")
                .and_then(|v| semver::Version::parse(v).ok()),
            semver::Version::parse(version),
        ) && running.cmp_precedence(&ours).is_gt()
        {
            return Err(SshError::Remote(
                "That server is newer than this app.".to_owned(),
            ));
        }
        let local = self
            .ssh
            .options
            .payload(&install.binaries, platform, Part::Server)
            .await?;
        if local
            .as_ref()
            .is_none_or(|file| report.get("installed") != Some(file.sha.as_str()))
        {
            self.upload(platform, local.as_ref(), version).await?;
        }
        Ok(())
    }

    async fn upload(
        &self,
        platform: Platform,
        local: Option<&Payload<'_>>,
        version: &str,
    ) -> Result<(), SshError> {
        let Some(file) = local else {
            let name = match platform {
                Platform::LinuxX64 => "x64",
                Platform::LinuxArm64 => "arm64",
            };
            return Err(SshError::MissingServerBinary(format!(
                "There is no Vanish server {version} for Linux {name} to install on this host."
            )));
        };
        let path = file.ready(version, platform).await?;
        let pinned = if self.ssh.options.deployment.is_some() {
            "yes"
        } else {
            "no"
        };
        let command = [
            "sh".to_owned(),
            "-c".to_owned(),
            format!("'pinned={pinned}; {UPLOAD}'"),
            "sh".to_owned(),
            version.to_owned(),
            file.sha.clone(),
        ];
        tracing::info!(host = %self.target.destination(), version, "installing the server over SSH");
        self.ssh
            .run(
                self.target,
                self.secrets,
                &["-o", "Compression=yes"],
                &command,
                Some(Input::File(path)),
                self.ssh.options.timeouts.upload,
            )
            .await
            .map(drop)
    }

    pub(crate) async fn stop(
        &self,
        launcher: Option<&str>,
        remove: bool,
    ) -> Result<Stopped, SshError> {
        let how = if remove { "remove" } else { "stop" };
        // It may wait for a launch that holds the lock.
        let limit = self.ssh.options.timeouts.launch;
        let args = [launcher.unwrap_or("-"), how];
        let report = self.script(STOP, &args, limit).await?;
        match report.get("stopped") {
            Some("yes") => Ok(Stopped::Stopped),
            Some("none") => Ok(Stopped::NotRunning),
            Some("foreign") => Ok(Stopped::StartedElsewhere),
            Some("external") => Ok(Stopped::External),
            _ => Err(SshError::Remote(
                "Stopping the remote server returned unparseable output.".to_owned(),
            )),
        }
    }

    /// The end of the server's log, to explain a server that does not answer.
    pub(crate) async fn log_tail(&self) -> String {
        let run = self
            .ssh
            .run(
                self.target,
                self.secrets,
                &[],
                &["sh".to_owned(), "-s".to_owned()],
                Some(Input::Text(format!("{{\n{COMMON}{LOG_TAIL}exit 0\n}}\n"))),
                self.ssh.options.timeouts.probe * 2,
            )
            .await;
        run.map(|text| text.trim().to_owned()).unwrap_or_default()
    }
}
