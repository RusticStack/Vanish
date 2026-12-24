#![allow(clippy::unwrap_used, clippy::panic)]

use vanish_db::{Database, Error, LockError, OwnerLock, Schema};

const NOTES: Schema = Schema {
    owner: "notes",
    steps: &["CREATE TABLE notes (id INTEGER PRIMARY KEY, body TEXT NOT NULL)"],
};

fn open() -> (tempfile::TempDir, Database) {
    let dir = tempfile::tempdir().unwrap();
    let database = Database::open(dir.path().join("state.sqlite")).unwrap();
    (dir, database)
}

async fn count(database: &Database) -> i64 {
    database
        .read(|connection| {
            Ok::<_, Error>(
                connection.query_row("SELECT count(*) FROM notes", [], |row| row.get(0))?,
            )
        })
        .await
        .unwrap()
}

async fn add(database: &Database, body: &'static str) -> Result<(), Error> {
    database
        .write(move |tx| {
            tx.prepare_cached("INSERT INTO notes (body) VALUES (?1)")?
                .execute([body])?;
            Ok(())
        })
        .await
}

#[tokio::test]
async fn opens_with_the_settings_of_the_original() {
    let (_dir, database) = open();
    let values = database
        .write(|tx| {
            let read = |name: &str| {
                tx.query_row(&format!("PRAGMA {name}"), [], |row| {
                    row.get::<_, rusqlite::types::Value>(0)
                })
            };
            Ok::<_, Error>(
                [
                    "journal_mode",
                    "auto_vacuum",
                    "foreign_keys",
                    "synchronous",
                    "busy_timeout",
                    "journal_size_limit",
                    "temp_store",
                ]
                .map(|name| format!("{name}={:?}", read(name).unwrap())),
            )
        })
        .await
        .unwrap();
    assert_eq!(
        values,
        [
            r#"journal_mode=Text("wal")"#,
            "auto_vacuum=Integer(2)",
            "foreign_keys=Integer(1)",
            "synchronous=Integer(1)",
            "busy_timeout=Integer(5000)",
            "journal_size_limit=Integer(134217728)",
            "temp_store=Integer(2)",
        ]
    );
}

use vanish_db::rusqlite;

#[tokio::test]
async fn commits_on_success_and_rolls_back_on_failure() {
    let (_dir, database) = open();
    database.migrate(NOTES).await.unwrap();
    add(&database, "kept").await.unwrap();
    let failed: Result<(), Error> = database
        .write(|tx| {
            tx.execute("INSERT INTO notes (body) VALUES ('dropped')", [])?;
            tx.execute("INSERT INTO missing VALUES (1)", [])?;
            Ok(())
        })
        .await;
    assert!(failed.is_err());
    assert_eq!(count(&database).await, 1);
    // A panic in one task leaves the writer usable.
    let panicked: Result<(), Error> = database.write(|_| panic!("boom")).await;
    assert!(matches!(panicked, Err(Error::Task)));
    add(&database, "after").await.unwrap();
    assert_eq!(count(&database).await, 2);
}

#[tokio::test]
async fn readers_cannot_write() {
    let (_dir, database) = open();
    database.migrate(NOTES).await.unwrap();
    let written: Result<usize, Error> = database
        .read(|connection| Ok(connection.execute("DELETE FROM notes", [])?))
        .await;
    assert!(written.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_writes_and_reads_all_happen() {
    let (_dir, database) = open();
    database.migrate(NOTES).await.unwrap();
    let tasks: Vec<_> = (0..100)
        .map(|_| {
            let database = database.clone();
            tokio::spawn(async move {
                add(&database, "note").await.unwrap();
                count(&database).await
            })
        })
        .collect();
    for task in tasks {
        assert!(task.await.unwrap() >= 1);
    }
    assert_eq!(count(&database).await, 100);
}

const TAGS: Schema = Schema {
    owner: "tags",
    steps: &["CREATE TABLE tags (name TEXT)"],
};

const STARRED: Schema = Schema {
    owner: "notes",
    steps: &[
        NOTES.steps[0],
        "ALTER TABLE notes ADD COLUMN starred INTEGER NOT NULL DEFAULT 0",
    ],
};

fn files(dir: &tempfile::TempDir) -> Vec<String> {
    let entries = std::fs::read_dir(dir.path()).unwrap();
    let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
    let mut names: Vec<_> = names.filter(|name| !name.contains('-')).collect();
    names.sort();
    names
}

async fn reopen(dir: &tempfile::TempDir, database: Database) -> Database {
    database.close().await.unwrap();
    Database::open(dir.path().join("state.sqlite")).unwrap()
}

#[tokio::test]
async fn an_older_file_is_copied_once_and_brought_up_to_date() {
    let (dir, database) = open();
    database.update(&[NOTES, TAGS]).await.unwrap();
    add(&database, "old").await.unwrap();
    let database = reopen(&dir, database).await;
    database.update(&[NOTES, TAGS]).await.unwrap();
    assert_eq!(files(&dir), ["state.sqlite"]);

    // What an earlier update kept goes.
    std::fs::write(dir.path().join("state.sqlite.v1"), "").unwrap();
    database.update(&[STARRED, TAGS]).await.unwrap();
    database.migrate(STARRED).await.unwrap();
    assert_eq!(count(&database).await, 1);
    let version = database.read(|connection| {
        let version =
            "SELECT user_version + (SELECT max(starred) FROM notes) FROM pragma_user_version";
        Ok::<i64, Error>(connection.query_row(version, [], |row| row.get(0))?)
    });
    assert_eq!(version.await.unwrap(), 3);
    assert_eq!(files(&dir), ["state.sqlite", "state.sqlite.v2"]);
    let copy = Database::open(dir.path().join("state.sqlite.v2")).unwrap();
    copy.update(&[NOTES, TAGS]).await.unwrap();
    assert_eq!(count(&copy).await, 1);
}

#[tokio::test]
async fn a_file_of_a_newer_program_is_left_alone() {
    let (dir, database) = open();
    database.update(&[STARRED, TAGS]).await.unwrap();
    // Also when only a crate this program does not know has more.
    for older in [&[NOTES, TAGS][..], &[STARRED][..]] {
        let error = database.update(older).await.unwrap_err();
        assert!(matches!(error, Error::Newer(_)), "{error}");
        assert!(error.to_string().contains("newer version of Vanish"));
    }
    assert_eq!(files(&dir), ["state.sqlite"]);
}

#[tokio::test]
async fn a_changed_step_and_a_file_without_versions_are_other_tables() {
    const CHANGED: Schema = Schema {
        owner: "notes",
        steps: &["CREATE TABLE notes (id INTEGER PRIMARY KEY, body BLOB NOT NULL)"],
    };
    const INDENTED: Schema = Schema {
        owner: "notes",
        steps: &["CREATE TABLE notes\r\n  (id INTEGER PRIMARY KEY, body TEXT NOT NULL)"],
    };
    let (dir, database) = open();
    database.update(&[NOTES]).await.unwrap();
    database.update(&[INDENTED]).await.unwrap();
    let error = database.update(&[CHANGED]).await.unwrap_err();
    assert!(matches!(error, Error::OtherTables(_)), "{error}");
    #[cfg(debug_assertions)]
    assert!(error.to_string().contains("Delete this folder"), "{error}");
    drop(dir);

    let (_dir, database) = open();
    let made = database.write(|tx| Ok::<_, Error>(tx.execute_batch("CREATE TABLE notes (id)")?));
    made.await.unwrap();
    assert!(matches!(
        database.update(&[NOTES]).await,
        Err(Error::OtherTables(_))
    ));
}

#[tokio::test]
async fn a_failed_step_keeps_the_ones_before_it() {
    let (_dir, database) = open();
    const BROKEN: Schema = Schema {
        owner: "notes",
        steps: &[NOTES.steps[0], "CREATE TABLE half (id); NOT SQL"],
    };
    assert!(database.migrate(BROKEN).await.is_err());
    database.migrate(STARRED).await.unwrap();
    add(&database, "works").await.unwrap();
    let half = database
        .read(|connection| Ok::<_, Error>(connection.prepare("SELECT 1 FROM half").is_ok()));
    assert!(!half.await.unwrap());
}

#[tokio::test]
async fn closing_leaves_one_complete_file() {
    let (dir, database) = open();
    database.migrate(NOTES).await.unwrap();
    add(&database, "note").await.unwrap();
    assert_eq!(count(&database).await, 1);
    database.close().await.unwrap();
    database.close().await.unwrap();

    let wal = dir.path().join("state.sqlite-wal");
    assert!(std::fs::metadata(wal).map_or(true, |wal| wal.len() == 0));
    let copy = dir.path().join("copy.sqlite");
    std::fs::copy(dir.path().join("state.sqlite"), &copy).unwrap();
    let copy = Database::open(copy).unwrap();
    assert_eq!(count(&copy).await, 1);
    assert!(matches!(add(&database, "late").await, Err(Error::Closed)));
    let read: Result<(), Error> = database.read(|_| Ok(())).await;
    assert!(matches!(read, Err(Error::Closed)));
}

#[test]
fn says_how_to_recover_from_a_damaged_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.sqlite");
    std::fs::write(&path, vec![b'x'; 4096]).unwrap();
    let Err(error) = Database::open(&path) else {
        panic!("a file of x is not a database");
    };
    assert!(matches!(error, Error::Damaged { .. }));
    assert!(
        error
            .to_string()
            .contains("damaged or is not a SQLite database")
    );
}

#[test]
fn only_one_owner_per_data_folder() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join("userdata");
    assert!(!OwnerLock::is_held(&dir).unwrap());
    assert!(!dir.exists());

    let owner = OwnerLock::claim(&dir).unwrap();
    assert!(matches!(
        OwnerLock::claim(&dir),
        Err(LockError::Owned { .. })
    ));
    assert!(OwnerLock::is_held(&dir).unwrap());
    #[cfg(windows)]
    assert!(std::fs::remove_file(dir.join("server-owner.lock")).is_err());

    drop(owner);
    assert!(!OwnerLock::is_held(&dir).unwrap());
    OwnerLock::claim(&dir).unwrap();
}

#[test]
fn somebody_who_only_looks_keeps_no_server_from_starting() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join("userdata");
    drop(OwnerLock::claim(&dir).unwrap());
    let locked = if cfg!(windows) {
        dir.join("server-owner.lock")
    } else {
        dir.clone()
    };
    let looks = std::fs::File::open(locked).unwrap();
    looks.lock_shared().unwrap();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(100));
            looks.unlock().unwrap();
        });
        OwnerLock::claim(&dir).unwrap();
    });
}
