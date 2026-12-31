//! Optional pieces of configuration. Subscribers never queue behind a probe for their first
//! snapshot. A concurrent lookup (including a retry after a Git timeout) is shared.

use std::net::{IpAddr, TcpStream};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Mutex;
use tokio::time::Instant;
use vanish_contracts::EditorId;

use crate::rpc::{blocking, joined};
use crate::server::Server;

const ASK_AGAIN: Duration = Duration::from_secs(10);
const SSH_PORT: u16 = 22;
/// The server asks itself, so silence means that nobody listens.
const SSH_ANSWERS_WITHIN: Duration = Duration::from_millis(300);

#[derive(Default)]
pub(crate) struct Probes(Mutex<Option<Arc<Answer>>>);

#[derive(Default, PartialEq, Eq)]
pub(super) struct Tools {
    pub editors: Vec<EditorId>,
    pub scratch: Option<String>,
    pub ssh: Option<IpAddr>,
}

pub(super) struct Answer {
    pub tools: Tools,
    scratch_known: bool,
    target: Option<IpAddr>,
    expires: Instant,
    retry_at: Instant,
}

enum Check {
    All,
    Scratch,
}

impl Probes {
    fn ready(&self, target: Option<IpAddr>) -> Option<Arc<Answer>> {
        self.0
            .try_lock()
            .ok()?
            .as_ref()
            .filter(|a| a.target == target && Instant::now() < a.expires)
            .cloned()
    }

    async fn resolve(
        &self,
        target: Option<IpAddr>,
        check: Check,
        discover: impl Future<Output = (Vec<EditorId>, Option<IpAddr>)>,
        git: impl Future<Output = (Option<String>, bool)>,
    ) -> Arc<Answer> {
        let mut last = self.0.lock().await;
        let old = last.as_ref().filter(|a| a.target == target);
        let now = Instant::now();
        if let Some(answer) = old {
            let ready = match check {
                Check::All => now < answer.expires,
                Check::Scratch => answer.scratch_known || now < answer.retry_at,
            };
            if ready {
                return answer.clone();
            }
        }

        // A Git timeout must not keep probing SSH or searching for editors. Conversely,
        // a new subscriber can refresh those without starting a second Git retry.
        let tools = old.filter(|_| matches!(check, Check::Scratch));
        let recent = old.filter(|a| now < a.retry_at);
        let ((editors, ssh), (scratch, scratch_known)) = tokio::join!(
            async {
                match tools {
                    Some(a) => (a.tools.editors.clone(), a.tools.ssh),
                    None => discover.await,
                }
            },
            async {
                match recent {
                    Some(a) => (a.tools.scratch.clone(), a.scratch_known),
                    None => git.await,
                }
            }
        );
        let until = Instant::now() + ASK_AGAIN;
        let answer = Arc::new(Answer {
            tools: Tools {
                editors,
                scratch,
                ssh,
            },
            scratch_known,
            target,
            expires: tools.map_or(until, |a| a.expires),
            retry_at: recent.map_or(until, |a| a.retry_at),
        });
        *last = Some(answer.clone());
        answer
    }
}

fn target(server: &Server) -> Option<IpAddr> {
    let own = server.on_tailnet.get()?;
    own.name()?;
    Some(own.address()?.ip())
}

pub(super) fn ready(server: &Server) -> Option<Arc<Answer>> {
    server.machine.config_probes.ready(target(server))
}

pub(super) async fn get(server: &Server) -> Arc<Answer> {
    probe(server, Check::All).await
}

async fn probe(server: &Server, check: Check) -> Arc<Answer> {
    let target = target(server);
    let machine = server.machine.clone();
    let folders = server.workspaces.folders().clone();
    // If the first client goes away, finish once for the other subscribers.
    joined(tokio::spawn(async move {
        let discover = async {
            let ssh = async {
                let ip = target?;
                blocking(move || {
                    let socket = (ip, SSH_PORT).into();
                    TcpStream::connect_timeout(&socket, SSH_ANSWERS_WITHIN)
                        .ok()
                        .map(|_| ip)
                })
                .await
            };
            let (editors, ssh) = tokio::join!(machine.editors.installed(), ssh);
            (editors.editors, ssh)
        };
        let git = blocking(move || (folders.scratch_root(), folders.is_scratch_known()));
        machine
            .config_probes
            .resolve(target, check, discover, git)
            .await
    }))
    .await
}

pub(super) async fn next(server: &Server, previous: Option<Arc<Answer>>) -> Arc<Answer> {
    let Some(mut old) = previous else {
        return get(server).await;
    };
    while !old.scratch_known {
        tokio::time::sleep_until(old.retry_at).await;
        let answer = probe(server, Check::Scratch).await;
        if answer.tools != old.tools {
            return answer;
        }
        old = answer;
    }
    std::future::pending().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::net::Ipv4Addr;
    use tokio::sync::oneshot;

    #[tokio::test(start_paused = true)]
    async fn cold_snapshots_do_not_wait_and_one_client_retries_a_timeout_for_both() {
        let probes = Probes::default();
        let target = Some(IpAddr::V4(Ipv4Addr::LOCALHOST));
        let calls = Cell::new(0);
        let (began, started) = oneshot::channel();
        let (resume, gate) = oneshot::channel();
        let first = probes.resolve(
            target,
            Check::All,
            async { (vec![EditorId::Idea], target) },
            async {
                calls.set(calls.get() + 1);
                began.send(()).unwrap();
                gate.await.unwrap();
                (None, false)
            },
        );
        let peers = async {
            started.await.unwrap();
            assert!(probes.ready(target).is_none());
            resume.send(()).unwrap();
            probes
                .resolve(target, Check::All, async { unreachable!() }, async {
                    unreachable!()
                })
                .await
        };
        let (left, right) = tokio::join!(first, peers);
        assert!(Arc::ptr_eq(&left, &right));
        assert_eq!(calls.get(), 1);
        assert!(probes.ready(target).unwrap().tools.scratch.is_none());
        assert!(probes.ready(None).is_none(), "another endpoint");
        assert!(!right.scratch_known);
        tokio::time::advance(ASK_AGAIN).await;
        assert!(probes.ready(target).is_none());

        let retry = || {
            probes.resolve(target, Check::Scratch, async { unreachable!() }, async {
                calls.set(calls.get() + 1);
                (Some("/scratch".to_owned()), true)
            })
        };
        let (left, right) = tokio::join!(retry(), retry());
        assert!(Arc::ptr_eq(&left, &right));
        assert_eq!(calls.get(), 2);
        assert_eq!(left.tools.editors, [EditorId::Idea]);
        assert_eq!(left.tools.ssh, target);
        assert_eq!(left.tools.scratch.as_deref(), Some("/scratch"));
        // Retrying Git did not extend the lifetime of the old SSH and editor answers.
        assert!(probes.ready(target).is_none());
        let next = probes
            .resolve(target, Check::All, async { (vec![], None) }, async {
                unreachable!()
            })
            .await;
        assert_eq!(next.tools.ssh, None);
        let warm = probes.ready(target).unwrap();
        assert_eq!(warm.tools.scratch.as_deref(), Some("/scratch"));
    }

    #[tokio::test(start_paused = true)]
    async fn refreshing_the_tools_does_not_postpone_a_pending_git_retry() {
        let probes = Probes::default();
        let tools = || async { (vec![], None) };
        let missing = || async { (None, false) };
        let first = probes.resolve(None, Check::All, tools(), missing()).await;
        tokio::time::advance(ASK_AGAIN).await;
        assert_eq!(first.retry_at, Instant::now());
        let failed = probes
            .resolve(None, Check::Scratch, async { unreachable!() }, missing())
            .await;
        tokio::time::advance(ASK_AGAIN / 2).await;
        let fresh = probes
            .resolve(None, Check::All, tools(), async { unreachable!() })
            .await;
        assert_eq!(fresh.retry_at, failed.retry_at);
        tokio::time::advance(ASK_AGAIN / 2).await;
        let settled = probes
            .resolve(None, Check::Scratch, async { unreachable!() }, async {
                (None, true)
            })
            .await;
        assert!(settled.scratch_known);
        assert_eq!(settled.expires, fresh.expires);
        assert!(Arc::ptr_eq(&settled, &probes.ready(None).unwrap()));
    }
}
