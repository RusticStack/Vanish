//! What went wrong on the way to a server over SSH or in WSL, in the order it was tried, and what to do.

use vanish_ssh::{SshError, SshTarget};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HopResult {
    Ok,
    Failed,
    Unchecked,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hop {
    pub label: String,
    pub result: HopResult,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnosis {
    pub headline: String,
    pub hops: Vec<Hop>,
    pub steps: Vec<String>,
    /// Labels and values.
    pub facts: Vec<(String, String)>,
}

/// The same for a WSL distribution.
fn diagnose_wsl(error: &SshError, target: &SshTarget, label: &str) -> Diagnosis {
    let by_hand = format!("wsl -d \"{}\"", target.host());
    let (failed, headline, steps) = match error {
        SshError::BadConfig(_) => (
            0,
            format!("{label} is no longer on this computer."),
            vec!["Take it from the list, or install the distribution again.".to_owned()],
        ),
        SshError::Local(_) | SshError::Unreachable(_) | SshError::TimedOut(_) => (
            1,
            format!("{label} does not start."),
            vec![format!(
                "Run {by_hand} in a terminal: it says what is wrong."
            )],
        ),
        SshError::UnsupportedPlatform(_) | SshError::MissingServerBinary(_) => (
            2,
            format!("Vanish cannot be put into {label}."),
            vec!["What went wrong is below.".to_owned()],
        ),
        _ => (
            2,
            format!("Vanish could not be started in {label}."),
            vec!["Try again. What the server said is below.".to_owned()],
        ),
    };
    let hops = [
        "Windows has the distribution",
        "It starts",
        "Vanish runs there",
    ];
    Diagnosis {
        headline,
        hops: hops_until(failed, hops.map(str::to_owned)),
        steps,
        facts: vec![
            ("Distribution".to_owned(), target.host().to_owned()),
            ("WSL said".to_owned(), error.to_string()),
        ],
    }
}

fn hops_until<const N: usize>(failed: usize, labels: [String; N]) -> Vec<Hop> {
    let hops = labels.into_iter().enumerate().map(|(index, label)| Hop {
        label,
        result: match index.cmp(&failed) {
            std::cmp::Ordering::Less => HopResult::Ok,
            std::cmp::Ordering::Equal => HopResult::Failed,
            std::cmp::Ordering::Greater => HopResult::Unchecked,
        },
    });
    hops.collect()
}

pub(crate) fn diagnose(error: &SshError, target: &SshTarget, label: &str) -> Diagnosis {
    if target.wsl {
        return diagnose_wsl(error, target, label);
    }
    let host = &target.hostname;
    let by_hand = format!("ssh {}", target.destination());
    let (failed, headline, steps) = match error {
        SshError::ClientMissing => (
            0,
            "This computer has no ssh program.".to_owned(),
            vec!["Install the OpenSSH client, then try again.".to_owned()],
        ),
        SshError::InvalidInput(_) | SshError::BadConfig(_) | SshError::Local(_) => (
            0,
            "ssh could not be used on this computer.".to_owned(),
            vec![format!(
                "Run {by_hand} in a terminal: it says what is wrong."
            )],
        ),
        SshError::UnknownHost(_) => (
            1,
            format!("There is no computer called {host}."),
            vec![
                "Check the name for a typing mistake.".to_owned(),
                "If the name only works in a VPN, connect the VPN.".to_owned(),
            ],
        ),
        SshError::Unreachable(_) | SshError::TimedOut(_) | SshError::Connection(_) => (
            1,
            format!("{label} does not answer."),
            vec![
                "Check that the server is switched on.".to_owned(),
                format!("Check the address: {by_hand} in a terminal should connect."),
                "If it is only reachable through a VPN, connect the VPN.".to_owned(),
            ],
        ),
        SshError::HostKeyUnknown(_) => (
            2,
            format!("ssh does not know {label} yet."),
            vec![
                format!("Run {by_hand} in a terminal once and compare the fingerprint it shows."),
                "Answer yes there if it is right, then try again here.".to_owned(),
            ],
        ),
        SshError::HostKeyChanged(_) => (
            2,
            format!("{label} shows another identity than before."),
            vec![
                "If the server was set up anew, remove its old key: ssh says how in a terminal."
                    .to_owned(),
                "If not, do not connect: somebody else may be answering.".to_owned(),
            ],
        ),
        SshError::AuthFailed(_)
        | SshError::AgentFailed(_)
        | SshError::AuthCancelled(_)
        | SshError::AuthTimedOut(_) => (
            2,
            format!("{label} did not let you in."),
            vec![
                "Check the user name.".to_owned(),
                format!("{by_hand} in a terminal should sign in with the same key or password."),
            ],
        ),
        SshError::UnsupportedPlatform(_) => (
            3,
            format!("Vanish cannot run on {label}."),
            vec!["Use a Linux server with a 64-bit Intel, AMD or ARM processor.".to_owned()],
        ),
        SshError::MissingServerBinary(_) => (
            3,
            "This copy of Vanish cannot be put on that server.".to_owned(),
            vec!["Install Vanish again: a part of it is missing.".to_owned()],
        ),
        SshError::ForwardingRefused(_) => (
            3,
            format!("{label} does not allow the connection to Vanish."),
            vec!["Allow AllowStreamLocalForwarding in the server's sshd_config.".to_owned()],
        ),
        SshError::Remote(_) | SshError::Tunnel(_) => (
            3,
            format!("Vanish could not be started on {label}."),
            vec!["Try again. What the server said is below.".to_owned()],
        ),
    };
    let hops = [
        "This computer can use ssh".to_owned(),
        format!("{host} answers"),
        "ssh signs in".to_owned(),
        "Vanish runs there".to_owned(),
    ];
    Diagnosis {
        headline,
        hops: hops_until(failed, hops),
        steps,
        facts: vec![
            ("Address".to_owned(), target.to_string()),
            ("ssh said".to_owned(), error.to_string()),
        ],
    }
}
