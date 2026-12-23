//! How much of a change is code, tests, mocks, generated files or prose, by the paths alone.

use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FileKind {
    Code,
    Tests,
    Mocks,
    Generated,
    Docs,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct LineCount {
    pub additions: u64,
    pub deletions: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ChangeBreakdown {
    pub code: LineCount,
    pub tests: LineCount,
    pub mocks: LineCount,
    pub generated: LineCount,
    pub docs: LineCount,
}

/// Lockfiles whose names say nothing else about them.
const GENERATED_FILES: [&str; 26] = [
    ".terraform.lock.hcl",
    "bun.lock",
    "bun.lockb",
    "cargo.lock",
    "composer.lock",
    "deno.lock",
    "flake.lock",
    "gemfile.lock",
    "go.sum",
    "go.work.sum",
    "gradle.lockfile",
    "mix.lock",
    "module.bazel.lock",
    "npm-shrinkwrap.json",
    "package-lock.json",
    "package.resolved",
    "packages.lock.json",
    "pdm.lock",
    "pipfile.lock",
    "pixi.lock",
    "pnpm-lock.yaml",
    "podfile.lock",
    "poetry.lock",
    "pubspec.lock",
    "uv.lock",
    "yarn.lock",
];
const GENERATED_DIRS: [&str; 3] = ["__generated__", "_generated", "generated"];
const MOCK_DIRS: [&str; 10] = [
    "__fixtures__",
    "__mocks__",
    "__snapshots__",
    "fakes",
    "fixture",
    "fixtures",
    "mock",
    "mocks",
    "stubs",
    "testdata",
];
const TEST_DIRS: [&str; 9] = [
    "__tests__",
    "__test__",
    "cypress",
    "e2e",
    "evals",
    "spec",
    "specs",
    "test",
    "tests",
];

/// A pattern that does not compile matches nothing; the fixture test would notice.
type Pattern = LazyLock<Option<Regex>>;

fn matches(pattern: &Pattern, text: &str) -> bool {
    pattern
        .as_ref()
        .is_some_and(|pattern| pattern.is_match(text))
}

macro_rules! pattern {
    ($name:ident, $source:expr) => {
        static $name: Pattern = LazyLock::new(|| Regex::new($source).ok());
    };
}

pattern!(
    GENERATED_NAME,
    r"(?i)(^zz_generated\.|\.generated\.|\.gen\.|\.(g|freezed)\.dart$|\.designer\.cs$|\.g(\.i)?\.cs$|\.pb\.(gw\.)?go$|\.(pb|grpc)\.swift$|\.pb(grpc|enum|json|server)?\.dart$|_pb2(_grpc)?\.pyi?$|_pb\.(js|ts|d\.ts)$|\.pb-c\.[ch]$|\.pb\.(cc|h)$|\.min\.(js|css)$|\.([cm]?js|jsx|d\.[cm]?ts|css)\.map$)"
);
pattern!(
    MOCK_NAME,
    r"(?i)(\.snap$|\.(mocks?|fixtures?|stubs?|fakes?)\.[^.]+$)"
);
// Case-sensitive after the prefix: `MockClock.ts` is a mock, `Mockup.ts` is not.
pattern!(
    MOCK_PREFIX,
    r"^([Mm]ocks?|[Ff]ixtures?|[Ss]tubs?|[Ff]akes?)([-_.A-Z]|$)"
);
pattern!(
    TEST_NAME,
    r"(?i)(\.(test|spec|e2e|eval|stories)\.[^.]+$|\.(test|spec)-d\.[cm]?[jt]sx?$|\.(cy|story)\.[cm]?[jt]sx?$|_(tests?|spec)\.[^.]+$|^test_.+\.py$|^tests\.(py|rs)$|\.tftest\.(hcl|json)$|^conftest\.py$|^(vitest|jest)\.setup\.[^.]+$|\.bats$)"
);
// Case-sensitive: `FooTest.java` is a test class, `Latest.java` is not.
pattern!(
    CLASS_TEST_NAME,
    r"((Tests?|Spec)\.(java|kt|kts|scala|groovy|cs|php|swift|m)|Tests?\.mm)$"
);
pattern!(CPP_FILE, r"(?i)\.(cc|cpp|cxx|mm|h|hpp)$");
pattern!(CPP_UNITTEST_NAME, r"(?i)_unittests?\.[^.]+$");
pattern!(CPP_CLASS_TEST_NAME, r"Tests?\.(cc|cpp|cxx)$");
pattern!(CPP_CLASS_TEST_DIR, r"^(ut|ft|unittests|localtests)_");
pattern!(
    STANDALONE_JS_TEST,
    r"(?i)^(test|spec)\.([cm]?[jt]s|[jt]sx)$"
);
pattern!(
    DOCS_NAME,
    r"(?i)^(?:readme|changelog|contributing|authors|contributors|license|licence|copying|notice)$|\.(md|mdx|markdown|rst|adoc|txt)$"
);
pattern!(
    LICENSE_VARIANT_NAME,
    r"^(?:LICEN[SC]E|Licen[sc]e|COPYING)[-_][0-9A-Za-z_-]+(?:\.[0-9]+)*$"
);
// Plain-text files that tools read as config or input, not prose.
pattern!(
    NOT_DOCS_NAME,
    r"(?i)^(requirements.*|(dev|test)-requirements|constraints.*|CMakeLists|robots|llms)\.txt$"
);
pattern!(REQUIREMENTS_PATH, r"(?i)(^|/)requirements/[^/]+\.txt$");

/// Sorts a changed file by common naming conventions. Test support (mocks, fixtures, snapshots)
/// is kept apart from the tests, so a reviewer sees how much of a change is logic.
#[must_use]
pub fn classify(path: &str) -> FileKind {
    let (folders, name) = path.rsplit_once('/').unwrap_or(("", path));
    let folders: Vec<String> = folders.split('/').map(str::to_lowercase).collect();
    let within = |set: &[&str]| folders.iter().any(|dir| set.contains(&dir.as_str()));
    if GENERATED_FILES.contains(&name.to_lowercase().as_str())
        || matches(&GENERATED_NAME, name)
        || within(&GENERATED_DIRS)
    {
        return FileKind::Generated;
    }
    if matches(&MOCK_NAME, name) || matches(&MOCK_PREFIX, name) || within(&MOCK_DIRS) {
        return FileKind::Mocks;
    }
    let cpp_test = matches(&CPP_FILE, name)
        && (matches(&CPP_UNITTEST_NAME, name)
            || within(&["unittests"])
            || (matches(&CPP_CLASS_TEST_NAME, name)
                && folders.iter().any(|dir| matches(&CPP_CLASS_TEST_DIR, dir))));
    if matches(&TEST_NAME, name)
        || matches(&CLASS_TEST_NAME, name)
        || matches(&STANDALONE_JS_TEST, name)
        || within(&TEST_DIRS)
        || cpp_test
    {
        return FileKind::Tests;
    }
    if (matches(&DOCS_NAME, name) || matches(&LICENSE_VARIANT_NAME, name))
        && !matches(&NOT_DOCS_NAME, name)
        && !matches(&REQUIREMENTS_PATH, path)
    {
        return FileKind::Docs;
    }
    FileKind::Code
}

/// Adds up the lines of every file under its kind.
pub fn summarize<'a>(files: impl IntoIterator<Item = (&'a str, u64, u64)>) -> ChangeBreakdown {
    let mut out = ChangeBreakdown::default();
    for (path, additions, deletions) in files {
        let bucket = match classify(path) {
            FileKind::Code => &mut out.code,
            FileKind::Tests => &mut out.tests,
            FileKind::Mocks => &mut out.mocks,
            FileKind::Generated => &mut out.generated,
            FileKind::Docs => &mut out.docs,
        };
        bucket.additions += additions;
        bucket.deletions += deletions;
    }
    out
}
