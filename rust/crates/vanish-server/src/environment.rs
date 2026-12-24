//! Who this server is: its id, name and what it can do.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use serde_json::{Value, json};
use vanish_contracts::EnvironmentId;
use vanish_settings::files::write_atomic;
use vanish_settings::settings::Settings;

use crate::VERSION;

/// The largest file a message may carry.
const MAX_UPLOAD_BYTES: u64 = 50 * 1024 * 1024;
/// Names this server instead of the computer's name.
const LABEL_ENV: &str = "VANISH_ENVIRONMENT_LABEL";

/// What a client may use. A capability is listed once its methods work.
const CAPABILITIES: &[&str] = &[
    "repositoryIdentity",
    "connectionProbe",
    "attachmentUploads",
    "questionAttachments",
    "sideChats",
    "vcsBranchStatus",
    "inlineMessageContext",
    "requiredWorktreeBootstrap",
    "worktreeLaunchWithoutBaseRef",
    "threadSettlement",
    "threadAutoSettlement",
    "storageCleanup",
    "storageCleanupRun",
    "deleteOldToolCalls",
    "databaseStorage",
    "textGeneratorUpdates",
    "agentMcpServerUpdates",
    "secretSourceCheck",
    "projectWorktreeCleanup",
    "settledWorktreeCleanup",
    "worktreesDirectory",
    "threadAutoSettlementScope",
    "threadRestartContinuation",
    "projectSettingsOverrides",
    "projectProviderInstanceOverrides",
    "threadSnooze",
    "threadForceStop",
    "hostPressure",
    "usageLimitSources",
    "providerWorkspaceSnapshotsOnDemand",
    "modelCatalogRefresh",
    "usagePriceOverrides",
    "usageModelAliases",
    "threadPinning",
    "threadPinReorder",
    "threadActiveReorder",
    "threadAutoSettleOptOut",
    "threadProjectFromScratch",
    "threadTitleRegeneration",
    "commandOutputStreaming",
    "threadVisitedTracking",
    "threadPullRequests",
    "threadPullRequestWatch",
    "threadPullRequestLinking",
    "serverResolvedCommandContext",
    "threadStop",
    "threadWorkspaceMoves",
    "localServerStop",
    "environmentIcon",
    "environmentName",
    "projectCloneTracking",
    "projectOrganization",
    "ignoredFileListing",
    "ignoredFileSearch",
    "windowsDrivePaths",
    "oneTimeSchedules",
    "freshContext",
    "scheduledTaskThreadModes",
    "scheduledTaskSendMode",
    "scheduledTaskGateScripts",
    "threadGroups",
    "threadImport",
    "runScopedThreadWait",
    "shellThreadFamilies",
    "shellOlderSettled",
];

pub(crate) struct Environment {
    pub(crate) id: EnvironmentId,
    /// The home folder of the user.
    pub(crate) home: PathBuf,
    pub(crate) hostname: String,
    machine_label: OnceLock<String>,
    settings: Arc<Settings>,
}

impl Environment {
    /// Reads or creates the id. Blocks.
    pub(crate) fn open(
        id_path: &Path,
        home: PathBuf,
        settings: Arc<Settings>,
    ) -> std::io::Result<Self> {
        let stored = match std::fs::read_to_string(id_path) {
            Ok(text) => text.trim().to_owned(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(error),
        };
        let id = if stored.is_empty() {
            let id = crate::ids::uuid()?;
            write_atomic(id_path, format!("{id}\n").as_bytes())?;
            id
        } else {
            stored
        };
        Ok(Self {
            id: EnvironmentId::new(id).map_err(std::io::Error::other)?,
            home,
            hostname: hostname(),
            machine_label: OnceLock::new(),
            settings,
        })
    }

    /// The name in the settings, else the computer's.
    pub(crate) fn label(&self) -> String {
        let named = self
            .settings
            .get()
            .map(|settings| settings.environment_name.trim().to_owned())
            .unwrap_or_default();
        if named.is_empty() {
            self.machine_label
                .get_or_init(|| machine_label(&self.hostname))
                .clone()
        } else {
            named
        }
    }

    /// `ExecutionEnvironmentDescriptor`.
    pub(crate) fn descriptor(&self) -> Value {
        let mut capabilities: serde_json::Map<String, Value> = CAPABILITIES
            .iter()
            .map(|name| ((*name).to_owned(), Value::Bool(true)))
            .collect();
        capabilities["windowsDrivePaths"] = cfg!(windows).into();
        capabilities.insert(
            "fileAttachments".to_owned(),
            json!({ "maxUploadBytes": MAX_UPLOAD_BYTES }),
        );
        capabilities.insert("wsAckWindow".to_owned(), 4.into());
        let mut platform = json!({
            "os": if cfg!(windows) { "windows" } else { "linux" },
            "arch": match std::env::consts::ARCH {
                "x86_64" => "x64",
                "aarch64" => "arm64",
                _ => "other",
            },
        });
        if let Some(machine) = machine() {
            platform["machine"] = machine.into();
        }
        json!({
            "environmentId": self.id.as_str(),
            "label": self.label(),
            "platform": platform,
            "serverVersion": VERSION,
            "orchestrationProtocolVersion": vanish_http::ORCHESTRATION_PROTOCOL,
            "capabilities": capabilities,
        })
    }
}

fn some_text(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn hostname() -> String {
    let name = if cfg!(windows) {
        std::env::var("COMPUTERNAME").ok()
    } else {
        std::fs::read_to_string("/proc/sys/kernel/hostname").ok()
    };
    name.and_then(|name| some_text(&name)).unwrap_or_default()
}

/// What this computer calls itself.
pub(crate) fn computer_name() -> String {
    machine_label(&hostname())
}

fn machine_label(hostname: &str) -> String {
    if let Some(label) = std::env::var(LABEL_ENV)
        .ok()
        .and_then(|label| some_text(&label))
    {
        return label;
    }
    if let Some(pretty) = std::fs::read_to_string("/etc/machine-info")
        .ok()
        .and_then(|text| pretty_hostname(&text))
    {
        return pretty;
    }
    if hostname.is_empty() {
        return "This computer".to_owned();
    }
    // WSL has the name of the Windows computer it runs on.
    if is_wsl() {
        return match std::env::var("WSL_DISTRO_NAME")
            .ok()
            .and_then(|name| some_text(&name))
        {
            Some(distro) => format!("{hostname} WSL ({distro})"),
            None => format!("{hostname} WSL"),
        };
    }
    hostname.to_owned()
}

fn is_wsl() -> bool {
    std::fs::read_to_string("/proc/sys/kernel/osrelease")
        .is_ok_and(|release| release.to_lowercase().contains("microsoft"))
}

/// `PRETTY_HOSTNAME` of `/etc/machine-info`.
fn pretty_hostname(text: &str) -> Option<String> {
    let value = text
        .lines()
        .find_map(|line| line.trim().strip_prefix("PRETTY_HOSTNAME="))?
        .trim();
    if let Some(quoted) = value
        .strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
    {
        // systemd escapes `"`, `\`, `` ` `` and `$` in double quotes.
        let mut plain = String::new();
        let mut characters = quoted.chars().peekable();
        while let Some(character) = characters.next() {
            match characters.peek() {
                Some(next) if character == '\\' && "\"\\`$".contains(*next) => {}
                _ => plain.push(character),
            }
        }
        return some_text(&plain);
    }
    let plain = value
        .strip_prefix('\'')
        .and_then(|value| value.strip_suffix('\''))
        .unwrap_or(value);
    some_text(plain)
}

/// What kind of computer this is, as far as Linux says.
fn machine() -> Option<&'static str> {
    if cfg!(windows) {
        return None;
    }
    if is_wsl() {
        return Some("linux");
    }
    let read = |name: &str| std::fs::read_to_string(format!("/sys/class/dmi/id/{name}")).ok();
    let names = format!(
        "{} {}",
        read("sys_vendor").unwrap_or_default(),
        read("product_name").unwrap_or_default()
    );
    machine_kind(&names, read("chassis_type")?.trim())
}

fn machine_kind(vendor_and_product: &str, chassis: &str) -> Option<&'static str> {
    // Virtual machines say so in their names, whatever chassis they claim.
    const VIRTUAL: [&str; 18] = [
        "qemu",
        "kvm",
        "bochs",
        "vmware",
        "virtualbox",
        "innotek",
        "xen",
        "parallels",
        "amazon ec2",
        "google compute engine",
        "digitalocean",
        "hetzner",
        "linode",
        "vultr",
        "scaleway",
        "openstack",
        "cloud",
        "virtual machine",
    ];
    let names = vendor_and_product.to_lowercase();
    if VIRTUAL.iter().any(|marker| names.contains(marker)) {
        return Some("cloud");
    }
    match chassis {
        "3" | "4" | "5" | "6" | "7" | "13" | "15" | "16" | "35" => Some("desktop"),
        "8" | "9" | "10" | "14" | "31" | "32" => Some("laptop"),
        "17" | "18" | "19" | "20" | "21" | "22" | "23" | "24" | "28" => Some("server"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_pretty_name() {
        assert_eq!(
            pretty_hostname("ICON_NAME=x\nPRETTY_HOSTNAME=\"Kell\\\"s \\$PC\"\n").as_deref(),
            Some("Kell\"s $PC")
        );
        assert_eq!(
            pretty_hostname("PRETTY_HOSTNAME='a b'").as_deref(),
            Some("a b")
        );
        assert_eq!(pretty_hostname("PRETTY_HOSTNAME="), None);
    }

    #[test]
    fn knows_virtual_machines() {
        assert_eq!(
            machine_kind("Microsoft Corporation Virtual Machine", "3"),
            Some("cloud")
        );
        assert_eq!(machine_kind("Dell Inc. XPS", "10"), Some("laptop"));
    }
}
