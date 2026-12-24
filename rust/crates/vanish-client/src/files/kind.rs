//! What a changed file is, by its path alone: code, tests, generated output, documentation.
//! The rules of `packages/shared/src/changedFileKind.ts`.

use std::sync::LazyLock;

use regex::Regex;

/// The groups a change is counted in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Code,
    Tests,
    Mocks,
    Generated,
    Docs,
}

impl Kind {
    /// In the order they are listed.
    pub const ALL: [Self; 5] = [
        Self::Code,
        Self::Tests,
        Self::Mocks,
        Self::Generated,
        Self::Docs,
    ];

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Code => "Code",
            Self::Tests => "Tests",
            Self::Mocks => "Mocks",
            Self::Generated => "Generated",
            Self::Docs => "Docs",
        }
    }
}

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

struct Rules {
    generated: Regex,
    mock_name: Regex,
    /// Case counts after the prefix: `MockClock.ts` is a mock, `Mockup.ts` is not.
    mock_prefix: Regex,
    test_name: Regex,
    /// Case counts: `FooTest.java` is a test class, `Latest.java` is not. `NativeFooSpec.mm` is a
    /// module's interface, so only `Test` counts there.
    test_class: Regex,
    cpp_file: Regex,
    cpp_unittest: Regex,
    /// `SVGTests.cpp` can be product code: a C++ class counts only in a folder such as `ut_host`.
    cpp_test_class: Regex,
    cpp_test_dir: Regex,
    script_test: Regex,
    docs_name: Regex,
    /// `LICENSE-MIT`. Case counts: `license-check` is a script.
    license: Regex,
    /// Plain text that tools read.
    not_docs: Regex,
    requirements: Regex,
}

static RULES: LazyLock<Option<Rules>> = LazyLock::new(|| {
    let rule = |pattern: &str| Regex::new(pattern).ok();
    Some(Rules {
        generated: rule(
            r"(?i)(^zz_generated\.|\.generated\.|\.gen\.|\.(g|freezed)\.dart$|\.designer\.cs$|\.g(\.i)?\.cs$|\.pb\.(gw\.)?go$|\.(pb|grpc)\.swift$|\.pb(grpc|enum|json|server)?\.dart$|_pb2(_grpc)?\.pyi?$|_pb\.(js|ts|d\.ts)$|\.pb-c\.[ch]$|\.pb\.(cc|h)$|\.min\.(js|css)$|\.([cm]?js|jsx|d\.[cm]?ts|css)\.map$)",
        )?,
        mock_name: rule(r"(?i)(\.snap$|\.(mocks?|fixtures?|stubs?|fakes?)\.[^.]+$)")?,
        mock_prefix: rule(r"^([Mm]ocks?|[Ff]ixtures?|[Ss]tubs?|[Ff]akes?)([-_.A-Z]|$)")?,
        test_name: rule(
            r"(?i)(\.(test|spec|e2e|eval|stories)\.[^.]+$|\.(test|spec)-d\.[cm]?[jt]sx?$|\.(cy|story)\.[cm]?[jt]sx?$|_(tests?|spec)\.[^.]+$|^test_.+\.py$|^tests\.(py|rs)$|\.tftest\.(hcl|json)$|^conftest\.py$|^(vitest|jest)\.setup\.[^.]+$|\.bats$)",
        )?,
        test_class: rule(
            r"((Tests?|Spec)\.(java|kt|kts|scala|groovy|cs|php|swift|m)|Tests?\.mm)$",
        )?,
        cpp_file: rule(r"(?i)\.(cc|cpp|cxx|mm|h|hpp)$")?,
        cpp_unittest: rule(r"(?i)_unittests?\.[^.]+$")?,
        cpp_test_class: rule(r"Tests?\.(cc|cpp|cxx)$")?,
        cpp_test_dir: rule(r"^(ut|ft|unittests|localtests)_")?,
        script_test: rule(r"(?i)^(test|spec)\.([cm]?[jt]s|[jt]sx)$")?,
        docs_name: rule(
            r"(?i)^(?:readme|changelog|contributing|authors|contributors|license|licence|copying|notice)$|\.(md|mdx|markdown|rst|adoc|txt)$",
        )?,
        license: rule(r"^(?:LICEN[SC]E|Licen[sc]e|COPYING)[-_][0-9A-Za-z_-]+(?:\.[0-9]+)*$")?,
        not_docs: rule(
            r"(?i)^(requirements.*|(dev|test)-requirements|constraints.*|CMakeLists|robots|llms)\.txt$",
        )?,
        requirements: rule(r"(?i)(^|/)requirements/[^/]+\.txt$")?,
    })
});

/// Sorts a changed file by its path. `/` is the only separator, as Git writes it.
#[must_use]
pub fn of(path: &str) -> Kind {
    let Some(rules) = RULES.as_ref() else {
        return Kind::Code;
    };
    let (above, name) = path.rsplit_once('/').unwrap_or(("", path));
    let folders: Vec<String> = above.split('/').map(str::to_lowercase).collect();
    let within = |names: &[&str]| {
        folders
            .iter()
            .any(|folder| names.contains(&folder.as_str()))
    };
    if GENERATED_FILES.contains(&name.to_lowercase().as_str())
        || rules.generated.is_match(name)
        || within(&GENERATED_DIRS)
    {
        return Kind::Generated;
    }
    if rules.mock_name.is_match(name) || rules.mock_prefix.is_match(name) || within(&MOCK_DIRS) {
        return Kind::Mocks;
    }
    let cpp_test = || {
        rules.cpp_file.is_match(name)
            && (rules.cpp_unittest.is_match(name)
                || within(&["unittests"])
                || (rules.cpp_test_class.is_match(name)
                    && folders
                        .iter()
                        .any(|folder| rules.cpp_test_dir.is_match(folder))))
    };
    if rules.test_name.is_match(name)
        || rules.test_class.is_match(name)
        || rules.script_test.is_match(name)
        || within(&TEST_DIRS)
        || cpp_test()
    {
        return Kind::Tests;
    }
    if (rules.docs_name.is_match(name) || rules.license.is_match(name))
        && !rules.not_docs.is_match(name)
        && !rules.requirements.is_match(path)
    {
        return Kind::Docs;
    }
    Kind::Code
}

/// Tests and what supports them.
#[must_use]
pub fn is_test(path: &str) -> bool {
    matches!(of(path), Kind::Tests | Kind::Mocks)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_sorted_as_the_original_does() {
        for (path, kind) in [
            ("src/app.ts", Kind::Code),
            ("Cargo.lock", Kind::Generated),
            ("api/user.pb.go", Kind::Generated),
            ("src/generated/x.rs", Kind::Generated),
            ("src/MockClock.ts", Kind::Mocks),
            ("src/Mockup.ts", Kind::Code),
            ("a/__snapshots__/b.txt", Kind::Mocks),
            ("src/app.test.tsx", Kind::Tests),
            ("java/FooTest.java", Kind::Tests),
            ("java/Latest.java", Kind::Code),
            ("tests/run.sh", Kind::Tests),
            ("src/SVGTests.cpp", Kind::Code),
            ("ut_host/SVGTests.cpp", Kind::Tests),
            ("README", Kind::Docs),
            ("docs/a.md", Kind::Docs),
            ("LICENSE-APACHE-2.0", Kind::Docs),
            ("license-check", Kind::Code),
            ("requirements.txt", Kind::Code),
            ("requirements/dev.txt", Kind::Code),
        ] {
            assert_eq!(of(path), kind, "{path}");
        }
        assert!(is_test("a/fixtures/b.json") && !is_test("a/b.json"));
    }
}
