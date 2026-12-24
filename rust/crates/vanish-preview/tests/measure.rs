//! Memory and processor time of the browser with one page: nobody looks, somebody looks at a still
//! page, a page that scrolls, one nobody looks at any more.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod support;
use serde_json::json;
use std::time::{Duration, Instant};
use support::{Reply, Site, Viewer, preview_with};
use vanish_preview_wire::stream::FromViewer;

/// Processes, private memory in MB, processor seconds: of the browser's processes and of this one.
fn usage(root: u32) -> (u32, f64, f64, f64, f64) {
    let me = std::process::id();
    let script = format!(
        "$all = Get-CimInstance Win32_Process -Property ProcessId,ParentProcessId; $ids = @({root}); do {{ $n = $ids.Count; $ids = @($ids + ($all | Where-Object {{ $ids -contains $_.ParentProcessId }} | ForEach-Object {{ $_.ProcessId }}) | Sort-Object -Unique) }} while ($ids.Count -gt $n); $p = Get-Process -Id $ids -ErrorAction SilentlyContinue; $m = Get-Process -Id {me}; [string]::Join(' ', @($ids.Count, (($p | Measure-Object PrivateMemorySize64 -Sum).Sum / 1MB), (($p | ForEach-Object {{ $_.TotalProcessorTime.TotalSeconds }} | Measure-Object -Sum).Sum), ($m.PrivateMemorySize64 / 1MB), $m.TotalProcessorTime.TotalSeconds)).Replace(',', '.')"
    );
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", &script])
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    let numbers: Vec<f64> = text
        .split_whitespace()
        .map(|n| n.parse().unwrap())
        .collect();
    (
        numbers[0] as u32,
        numbers[1],
        numbers[2],
        numbers[3],
        numbers[4],
    )
}

fn report(
    what: &str,
    root: u32,
    before: (Instant, (u32, f64, f64, f64, f64)),
    pictures: Option<(usize, usize)>,
) {
    let now = usage(root);
    let time = before.0.elapsed().as_secs_f64();
    println!(
        "MEASURE {what}: {} processes, {:.0} MB, browser {:.1} % of a core, server {:.0} MB and {:.1} %{}",
        now.0,
        now.1,
        (now.2 - before.1.2) / time * 100.0,
        now.3,
        (now.4 - before.1.4) / time * 100.0,
        pictures.map_or_else(String::new, |(count, bytes)| format!(
            ", {:.1} pictures/s, {:.1} MB/s",
            count as f64 / time,
            bytes as f64 / time / 1e6
        )),
    );
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measurement"]
async fn measure() {
    let row = |n: usize| {
        format!(
            "<article style='margin:16px;padding:16px;border:1px solid #ccc;border-radius:8px'><h2>Order {n}</h2><p>{}</p><button>Open</button></article>",
            "Three containers wait at the quay for their papers. ".repeat(8)
        )
    };
    let body = format!(
        "<!doctype html><title>Long</title><style>body{{font:16px Arial;margin:0}}</style>{}",
        (0..400).map(row).collect::<String>()
    );
    let site = Site::new(move |_| Reply::html(&body)).await;
    let running = preview_with(None, Some(Duration::from_secs(5)));
    let started = Instant::now();
    let opened = running
        .call("one", "preview_open", json!({ "url": site.url("/") }))
        .await
        .unwrap();
    println!(
        "MEASURE first tab open after {} ms",
        started.elapsed().as_millis()
    );
    let tab = opened["tabId"].as_str().unwrap().to_owned();
    let root = running.preview.processes()[0];
    tokio::time::sleep(Duration::from_secs(3)).await;
    let before = (Instant::now(), usage(root));
    tokio::time::sleep(Duration::from_secs(10)).await;
    report("still page, nobody looks", root, before, None);

    let mut viewer = Viewer::new(&running.preview, &tab).await;
    viewer.follow(Duration::from_secs(3)).await;
    let before = (Instant::now(), usage(root));
    let count = viewer.follow(Duration::from_secs(20)).await;
    report("still page, one viewer", root, before, Some((count, 0)));

    viewer.say(&FromViewer::ReleaseControl).await;
    let scroll = "(() => { let y = 0; globalThis.going = true; const step = () => { y = (y + 12) % 20000; scrollTo(0, y); if (globalThis.going) requestAnimationFrame(step); }; step(); return 1; })()";
    running.value("one", scroll).await;
    viewer.follow(Duration::from_secs(2)).await;
    let bytes: usize = viewer.pictures.iter().map(Vec::len).sum();
    let before = (Instant::now(), usage(root));
    let count = viewer.follow(Duration::from_secs(15)).await;
    let sent = viewer.pictures.iter().map(Vec::len).sum::<usize>() - bytes;
    report("scrolling, one viewer", root, before, Some((count, sent)));
    let end = viewer.pictures.last().unwrap();
    std::fs::write(std::env::var("VANISH_MEASURE_PICTURE").unwrap(), end).unwrap();

    viewer.say(&FromViewer::Pause).await;
    viewer.follow(Duration::from_secs(1)).await;
    let before = (Instant::now(), usage(root));
    tokio::time::sleep(Duration::from_secs(3)).await;
    report(
        "scrolling, nobody looks, before it stops",
        root,
        before,
        None,
    );
    tokio::time::sleep(Duration::from_secs(4)).await;
    let before = (Instant::now(), usage(root));
    tokio::time::sleep(Duration::from_secs(10)).await;
    report("scrolling, nobody looks, stopped", root, before, None);
    running.preview.close().await;
}
