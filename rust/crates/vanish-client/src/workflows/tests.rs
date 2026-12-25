use std::sync::Arc;

use serde_json::{Value, json};
use vanish_contracts::{WorkflowRunDetail, WorkflowRunsUpdate};

use super::words::{agent_said, beginning, preview, reference_label};
use super::*;

const START: i64 = 1_790_000_000_000;

fn at(seconds: i64) -> String {
    vanish_contracts::DateTimeUtc::from_epoch_millis(START + seconds * 1_000)
        .unwrap()
        .to_string()
}

fn with(mut base: Value, more: &Value) -> Value {
    for (key, value) in more.as_object().unwrap() {
        base[key] = value.clone();
    }
    base
}

fn run(id: &str, more: &Value) -> Value {
    let base = json!({
        "runId": id, "workflow": "fix-issue", "version": 1, "title": format!("Run {id}"),
        "status": "running", "detail": null, "result": null, "subject": null, "tags": [],
        "parentRunId": null, "parentStep": null, "pauses": 0, "resumesAt": null, "retired": false,
        "startedAt": at(0), "updatedAt": at(0), "endedAt": null,
    });
    with(base, more)
}

fn asked(run: &str, name: &str, seconds: i64, more: &Value) -> Value {
    let request = json!({ "title": "Ship it?", "choices": ["yes", "no"] });
    let base = json!({
        "runId": run, "workflow": "fix-issue", "name": name, "request": request,
        "askedAt": at(seconds), "kind": "ship", "thread": null,
    });
    with(base, more)
}

fn step(name: &str, kind: &str, from: i64, to: Option<i64>, more: &Value) -> Value {
    let base = json!({
        "name": name, "kind": kind, "status": if to.is_some() { "completed" } else { "running" },
        "attempts": 1, "detail": null, "threadId": null, "environmentId": null, "result": null,
        "said": null, "startedAt": at(from), "endedAt": to.map(at),
    });
    with(base, more)
}

fn board(runs: &[Value], questions: &[Value]) -> Board {
    let mut board = Board::default();
    let workflows = json!([{
        "name": "fix-issue", "version": 1, "triggers": [],
        "asks": [{ "kind": "ship", "label": "Ship" }],
    }]);
    apply(
        &mut board,
        json!({ "workflows": workflows, "runs": runs, "questions": questions }),
    );
    board
}

fn apply(board: &mut Board, update: Value) {
    board.apply(serde_json::from_value::<WorkflowRunsUpdate>(update).unwrap());
}

fn change(runs: &[Value], questions: &[Value], closed: &[Value]) -> Value {
    json!({
        "_tag": "changed", "runs": runs, "removed": [], "questions": questions, "closed": closed,
    })
}

fn story(run: Value, steps: &[Value], children: &[Value], board: &Board) -> Story {
    let detail = json!({ "run": run, "steps": steps, "references": [], "children": children });
    Story::tell(
        Arc::new(serde_json::from_value::<WorkflowRunDetail>(detail).unwrap()),
        board,
    )
}

fn keys(rows: &[Row]) -> Vec<&str> {
    rows.iter().map(|row| row.key.as_str()).collect()
}

fn all() -> Filter {
    Filter {
        scope: Scope::All,
        ..Filter::default()
    }
}

#[test]
fn all_runs_start_with_what_waits_and_hang_invoked_runs_under_their_root() {
    let ended = |seconds| json!({ "status": "completed", "endedAt": at(seconds), "updatedAt": at(seconds) });
    let board = board(
        &[
            run(
                "child",
                &json!({ "parentRunId": "root", "parentStep": "ask", "workflow": "review" }),
            ),
            run("late", &ended(90)),
            run("early", &ended(50)),
            run(
                "busy",
                &json!({ "status": "waiting", "detail": "agent write", "updatedAt": at(70) }),
            ),
            run(
                "root",
                &json!({ "status": "waiting", "detail": "run child", "updatedAt": at(10) }),
            ),
            run("skipped", &json!({ "status": "skipped", "endedAt": at(5) })),
        ],
        &[asked("child", "ship", 40, &json!({}))],
    );
    let rows = board.rows(&all());
    assert_eq!(
        keys(&rows),
        ["run:root", "run:busy", "run:late", "run:early"]
    );
    let root = &rows[0];
    assert_eq!((root.phase.as_str(), root.tone), ("Ship", Tone::Input));
    assert_eq!(root.since, START + 40_000);
    assert!(root.question.is_some());
    assert_eq!(
        (rows[1].phase.as_str(), rows[1].tone),
        ("Working", Tone::Working)
    );

    let skipped = Filter {
        skipped: true,
        ..all()
    };
    assert_eq!(board.rows(&skipped).len(), 5);
    assert_eq!(board.facts().skipped, 1);
    // The workflow of an invoked run finds the work it is part of.
    let reviews = Filter {
        workflow: Some("review".into()),
        ..all()
    };
    assert_eq!(keys(&board.rows(&reviews)), ["run:root"]);
    let worded = Filter {
        text: "FIX late".into(),
        ..all()
    };
    assert_eq!(keys(&board.rows(&worded)), ["run:late"]);
}

#[test]
fn a_working_run_names_its_step_and_one_that_sleeps_does_not() {
    let progress = json!({ "done": 3, "failed": 0, "step": {
        "name": "run-the_tests", "kind": "step", "status": "running", "startedAt": at(20),
    } });
    let board = board(
        &[
            run("a", &json!({ "progress": progress, "updatedAt": at(30) })),
            run(
                "b",
                &json!({ "progress": progress, "status": "waiting", "detail": "sleep nap" }),
            ),
        ],
        &[],
    );
    let rows = board.rows(&all());
    assert_eq!((rows[0].phase.as_str(), rows[0].done), ("run the tests", 3));
    assert_eq!(rows[0].since, START + 20_000);
    assert_eq!(rows[0].alive_at, Some(START + 30_000));
    assert_eq!(
        (rows[1].phase.as_str(), rows[1].alive_at),
        ("Sleeping", None)
    );
}

#[test]
fn what_needs_you_is_questions_and_paused_runs_and_keeps_what_was_answered() {
    let mut board = board(
        &[
            run("a", &json!({})),
            run("b", &json!({})),
            run(
                "stuck",
                &json!({ "status": "paused", "detail": "no disk", "updatedAt": at(15) }),
            ),
            run(
                "again",
                &json!({ "status": "paused", "resumesAt": at(500) }),
            ),
        ],
        &[
            asked("a", "ship", 10, &json!({})),
            asked("b", "name", 20, &json!({ "kind": "undeclared" })),
        ],
    );
    let needs = Filter::default();
    let a = r#"["a","ship"]"#;
    let b = r#"["b","name"]"#;
    assert_eq!(keys(&board.rows(&needs)), [a, "run:stuck", b]);
    let kinds = board.facts().kinds;
    let kinds: Vec<_> = kinds
        .iter()
        .map(|kind| (kind.label.as_str(), kind.count))
        .collect();
    assert_eq!(kinds, [("Ship", 1), ("Other", 1), ("Paused", 1)]);
    let newest = Filter {
        newest_first: true,
        ..Filter::default()
    };
    assert_eq!(keys(&board.rows(&newest)), [b, "run:stuck", a]);

    board.answer(a, "yes");
    apply(
        &mut board,
        change(&[], &[], &[json!({ "runId": "a", "name": "ship" })]),
    );
    let rows = board.rows(&needs);
    assert_eq!(keys(&rows), [a, "run:stuck", b], "the rows do not move");
    assert_eq!(rows[0].answered.as_deref(), Some("yes"));
    assert!(!board.is_open(a) && board.question(a).is_some());
    let facts = board.facts();
    assert_eq!((facts.waiting, facts.answered), (2, 1));

    // Asked again under the same name, it is a question like any other.
    apply(
        &mut board,
        change(&[], &[asked("a", "ship", 99, &json!({}))], &[]),
    );
    assert!(board.is_open(a));
    assert_eq!(keys(&board.rows(&needs)), ["run:stuck", b, a]);
}

#[test]
fn a_change_keeps_the_newest_run_first() {
    let mut board = board(&[run("a", &json!({}))], &[]);
    let newer = run("b", &json!({ "startedAt": at(5), "updatedAt": at(5) }));
    apply(&mut board, change(&[newer], &[], &[]));
    assert_eq!(keys(&board.rows(&all())), ["run:b", "run:a"]);
    let mut gone = change(&[], &[], &[]);
    gone["removed"] = json!(["b"]);
    gone["unlisted"] = json!({ "runs": 2, "questions": 4 });
    apply(&mut board, gone);
    assert_eq!(keys(&board.rows(&all())), ["run:a"]);
    assert_eq!(board.facts().waiting, 4);
}

#[test]
fn quick_steps_fold_and_steps_at_once_stand_together() {
    let board = Board::default();
    let steps = [
        step(
            "@pool:review",
            "queue",
            0,
            Some(0),
            &json!({ "detail": "review" }),
        ),
        step(
            "checkout",
            "step",
            0,
            Some(0),
            &json!({ "result": { "branch": "main" } }),
        ),
        step("read", "step", 0, Some(0), &json!({})),
        step("plan", "step", 0, Some(0), &json!({})),
        step(
            "write",
            "agent",
            1,
            Some(60),
            &json!({ "said": "**Done.** Two files.", "threadId": "t1" }),
        ),
        step("lint", "step", 61, Some(70), &json!({ "result": "clean" })),
        step(
            "test",
            "step",
            62,
            Some(65),
            &json!({ "status": "failed", "detail": "exit 1\nmore" }),
        ),
        step("review", "agent", 71, None, &json!({ "threadId": "t2" })),
        step("nap", "sleep", 72, None, &json!({ "detail": at(600) })),
    ];
    let story = story(run("r", &json!({})), &steps, &[], &board);
    let told: Vec<_> = story
        .lines()
        .iter()
        .map(|line| (line.kind, line.name.as_str(), line.inside, line.tone))
        .collect();
    assert_eq!(
        told,
        [
            (
                LineKind::Quick,
                "checkout · read and 1 more",
                false,
                LineTone::Done
            ),
            (LineKind::Step, "write", false, LineTone::Done),
            (LineKind::Fork, "2 in parallel", false, LineTone::Failed),
            (LineKind::Step, "lint", true, LineTone::Done),
            (LineKind::Step, "test", true, LineTone::Failed),
            (LineKind::Fork, "2 in parallel", false, LineTone::Working),
            (LineKind::Step, "review", true, LineTone::Working),
            (LineKind::Step, "nap", true, LineTone::Quiet),
        ]
    );
    let notes: Vec<_> = story
        .lines()
        .iter()
        .map(|line| line.note.as_deref())
        .collect();
    assert_eq!(notes[1], Some("Done."));
    assert_eq!(notes[3], Some("clean"));
    assert_eq!(notes[4], Some("exit 1"));
    assert_eq!(story.lines()[7].wakes_at, Some(START + 600_000));
    assert_eq!(story.head().shown.as_deref(), Some("step:nap"));

    assert!(
        !story
            .evidence()
            .iter()
            .any(|step| step.name == "@pool:review")
    );

    let quick = story.card("quick:checkout").unwrap();
    assert_eq!(quick.steps.len(), 3);
    assert_eq!(quick.steps[0].facts[0].value, "main");
    let write = story.card("step:write").unwrap();
    assert_eq!(write.kind, CardKind::Agent);
    assert_eq!(write.agent.unwrap().thread, "t1");
    assert_eq!(
        story.card("step:test").unwrap().problem.as_deref(),
        Some("exit 1\nmore")
    );
    assert!(story.card("step:gone").is_none());
}

#[test]
fn a_wait_for_a_place_in_a_pool_is_told_by_the_pools_name() {
    let waiting = step("@pool:review", "queue", 0, None, &json!({ "ahead": 2 }));
    let story = story(run("r", &json!({})), &[waiting], &[], &Board::default());
    let [line] = story.lines() else {
        panic!("one line")
    };
    assert_eq!(line.name, "review");
    assert_eq!(line.verb.as_deref(), Some("queued, 2 ahead"));
}

#[test]
fn an_invoked_run_is_told_by_the_wait_for_it() {
    let child = run(
        "c",
        &json!({
            "parentRunId": "r", "parentStep": "review", "title": "Review it", "workflow": "review",
            "status": "waiting", "detail": "agent look",
        }),
    );
    let steps = [
        step("review/start", "step", 0, Some(2), &json!({})),
        step("review", "wait", 2, None, &json!({})),
    ];
    let board = Board::default();
    let story = story(run("r", &json!({})), &steps, &[child], &board);
    let [line] = story.lines() else {
        panic!("{:?}", story.lines());
    };
    assert_eq!(line.name, "Review it");
    assert_eq!(line.verb.as_deref(), Some("look is working"));
    let card = story.card("step:review").unwrap();
    assert_eq!((card.kind, card.run.as_deref()), (CardKind::Run, Some("c")));
    assert_eq!(card.words.as_deref(), Some("Working · look is working"));
}

#[test]
fn answers_say_who_and_a_question_taken_back_says_so() {
    let answered = json!({ "choice": "no", "reason": "too big", "answeredBy": "Vanish client" });
    let steps = [
        step("ship", "ask", 0, Some(30), &json!({ "result": answered })),
        step(
            "bot",
            "ask",
            40,
            Some(50),
            &json!({ "result": { "choice": "yes", "answeredBy": "ci" } }),
        ),
        step(
            "late",
            "ask",
            60,
            Some(70),
            &json!({ "detail": "withdrawn by plan: not needed" }),
        ),
        step("open", "ask", 80, None, &json!({})),
    ];
    let of = run("r", &json!({}));
    let board = board(
        std::slice::from_ref(&of),
        &[asked("r", "open", 80, &json!({}))],
    );
    let story = story(of, &steps, &[], &board);
    let notes: Vec<_> = story
        .lines()
        .iter()
        .map(|line| line.note.as_deref())
        .collect();
    assert_eq!(
        notes,
        [
            Some("You said no"),
            Some("ci said yes"),
            Some("withdrawn by plan: not needed"),
            None
        ]
    );
    assert_eq!(story.lines()[3].verb.as_deref(), Some("Asks you"));
    assert_eq!(story.lines()[3].tone, LineTone::Input);
    let card = story.card("step:ship").unwrap().answer.unwrap();
    assert_eq!((card.who, card.reason.as_deref()), (None, Some("too big")));
    assert_eq!(story.head().questions.len(), 1);
    assert_eq!(story.head().word, "Needs you");
    // The step may arrive after the question.
    let early = Story::tell(
        Arc::new(
            serde_json::from_value(
                json!({ "run": run("r", &json!({})), "steps": [], "references": [] }),
            )
            .unwrap(),
        ),
        &board,
    );
    assert_eq!(early.lines()[0].kind, LineKind::Question);
}

#[test]
fn a_paused_run_names_the_step_it_stopped_at() {
    let steps = [
        step("build", "step", 0, Some(5), &json!({})),
        step(
            "deploy",
            "step",
            6,
            Some(9),
            &json!({ "status": "failed", "attempts": 3, "detail": "refused" }),
        ),
    ];
    let paused = json!({ "status": "paused", "detail": "deploy failed", "pauses": 1 });
    let board = Board::default();
    let told = story(run("r", &paused), &steps, &[], &board);
    let pause = told.head().pause.clone().unwrap();
    assert_eq!(
        (pause.step.as_deref(), pause.attempts, pause.kept),
        (Some("deploy"), 3, true)
    );
    assert_eq!(pause.reason.as_deref(), Some("refused"));
    assert_eq!(told.head().shown.as_deref(), Some("step:deploy"));
    assert_eq!(told.lines().len(), 2);
    // A pause of the workflow itself has a line of its own.
    let told = story(run("r", &paused), &steps[..1], &[], &board);
    assert_eq!(told.lines()[1].kind, LineKind::Pause);
    assert_eq!(told.head().shown.as_deref(), Some("pause"));
}

#[test]
fn an_ended_run_shows_its_result_or_the_last_thing_said() {
    let board = Board::default();
    let steps = [step(
        "write",
        "agent",
        0,
        Some(60),
        &json!({ "said": "All good." }),
    )];
    let done =
        |result: Value| json!({ "status": "completed", "endedAt": at(60), "result": result });
    let quiet = story(run("r", &done(Value::Null)), &steps, &[], &board);
    assert_eq!(quiet.head().shown.as_deref(), Some("step:write"));
    assert_eq!(quiet.lines().len(), 1, "that it finished is in the head");
    let result = done(json!({ "url": "https://example.com", "files": 2 }));
    let told = story(run("r", &result), &steps, &[], &board);
    assert_eq!(told.head().shown.as_deref(), Some("end"));
    assert_eq!(told.card("end").unwrap().facts.len(), 2);
    let stopped = json!({ "status": "cancelled", "endedAt": at(60), "detail": "enough\nof it" });
    let told = story(run("r", &stopped), &steps, &[], &board);
    assert_eq!(told.lines()[1].note.as_deref(), Some("enough"));
}

#[test]
fn a_question_keeps_what_it_can_read() {
    let request = json!({
        "title": " ", "choices": ["merge", "stop", 7],
        "choiceDetails": [{ "value": "stop", "description": "Closes it.", "requireReason": true }],
        "links": [
            { "label": "Diff", "url": "https://example.com/d" },
            { "label": "Bad", "url": "file:///c:/x" },
        ],
        "data": { "body": "# Hello" },
    });
    let of = asked(
        "r",
        "merge-it",
        0,
        &json!({ "request": request, "thread": { "threadId": "t", "environmentId": null } }),
    );
    let board = board(&[run("r", &json!({}))], &[of]);
    let question = board.questions("r").next().unwrap();
    assert_eq!(question.title, "merge-it");
    assert_eq!(question.kind, "Ship");
    assert_eq!(question.body.as_deref(), Some("# Hello"));
    let choices: Vec<_> = question
        .choices
        .iter()
        .map(|choice| {
            (
                choice.value.as_str(),
                choice.description.as_deref(),
                choice.needs_reason,
            )
        })
        .collect();
    assert_eq!(
        choices,
        [("merge", None, false), ("stop", Some("Closes it."), true)]
    );
    assert_eq!(question.links.len(), 1);
    assert_eq!(question.agent.unwrap().thread, "t");
}

#[test]
fn previews_drop_the_marks_of_markdown() {
    for (markdown, shown) in [
        (
            "# Title\n\nThe **fix** is in `src/a_b.rs`. More.",
            "The fix is in src/a_b.rs.",
        ),
        (
            "```\ncode\n```\n- See [the diff](https://x.y/z) now",
            "See the diff now",
        ),
        (
            "Runs *all* files in src/**/*.ts and __init__",
            "Runs all files in src/**/*.ts and init",
        ),
        ("2 * 3 is 6", "2 * 3 is 6"),
        ("Version 1.2 is out! Yes", "Version 1.2 is out!"),
        ("", ""),
    ] {
        assert_eq!(preview(markdown), shown, "{markdown}");
    }
}

#[test]
fn a_long_reply_starts_with_whole_paragraphs() {
    assert_eq!(beginning("Short.", 10), None);
    let text = "First.\n\n```\na\n\nb\n```\n\nLast one.";
    assert_eq!(beginning(text, 12).as_deref(), Some("First."));
    assert_eq!(
        beginning(text, 24).as_deref(),
        Some("First.\n\n```\na\n\nb\n```")
    );
    assert_eq!(
        beginning("one two three four", 12).as_deref(),
        Some("one two…")
    );
}

#[test]
fn an_agents_result_is_its_words_and_short_facts() {
    let long =
        "It took a while, but every one of the failing tests passes now, and nothing else changed.";
    let result = json!({
        "failingTests": 0, "pull_request": "#12", "ok": true, "summary": long,
        "files": ["a.rs", "b.rs"], "nested": { "a": 1 },
    });
    let (said, facts) = agent_said(Some(&result), None);
    assert_eq!(said.as_deref(), Some(long));
    let mut facts: Vec<_> = facts
        .iter()
        .map(|fact| {
            (
                fact.label.as_deref().unwrap_or_default(),
                fact.value.as_str(),
            )
        })
        .collect();
    facts.sort_unstable();
    assert_eq!(
        facts,
        [
            ("failing tests", "0"),
            ("files", "a.rs, b.rs"),
            ("ok", "yes"),
            ("pull request", "#12")
        ]
    );
}

#[test]
fn references_are_called_what_people_call_them() {
    let label = |kind: &str, address: Value, title: &str, url: Option<&str>| {
        let subject =
            json!({ "kind": kind, "key": "k", "address": address, "title": title, "url": url });
        reference_label(&serde_json::from_value(subject).unwrap())
    };
    assert_eq!(
        label("pullRequest", json!({ "number": 412 }), "Fix", None),
        "#412"
    );
    assert_eq!(label("issue", json!({ "key": "12" }), "Bug", None), "#12");
    assert_eq!(
        label("issue", json!({ "key": "ABC-1" }), "Bug", None),
        "ABC-1"
    );
    assert_eq!(
        label("link", json!({}), "", Some("https://ci.example.com/7?a")),
        "ci.example.com"
    );
}
