//! Per-file content identities: what was diffed and everything that could change how git diffed
//! it, so a client can keep a patch it already has.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sha1::Sha1;
use sha2::{Digest, Sha256};
use tokio::io::AsyncReadExt as _;
use tokio_util::sync::CancellationToken;

use super::patch::{Numstat, RawMeta, section_names_file, split_patch};
use super::types::FileStat;
use super::untracked::METADATA_MAX_OUTPUT_BYTES;
use crate::exec::{Call, CommitDriver, DriverError};
use crate::git::EnvChanges;
use crate::paths;
use crate::text::{hex, utf16_len};

pub(super) const MAX_FILE_BYTES: usize = 128 * 1024;
pub(super) const TOTAL_BYTES: usize = 1024 * 1024;
const PATHSPEC_CHUNK_UNITS: usize = 8_000;
/// The empty blob in SHA-1 and SHA-256 repositories.
const EMPTY_BLOBS: [&str; 2] = [
    "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391",
    "473a0f4c3be8a93681a267e3b1e9a7dcda1185436fe141f7749120a303721813",
];

/// What the fingerprint hashed for the new side.
#[derive(Debug, Clone)]
enum NewContent {
    /// The blob id from `--raw`.
    Blob(String),
    Worktree {
        bytes: Arc<Vec<u8>>,
        /// Set when git may convert the bytes on the way in.
        filter_path: Option<String>,
        /// The index holds LF-only text or the empty blob, so CRLF conversion is not inhibited.
        lf_index: bool,
    },
}

/// Kept for a file read, to confirm afterwards that git diffed the same blobs and modes.
#[derive(Debug, Clone)]
pub(super) struct Hashed {
    meta: RawMeta,
    binary: bool,
    new: NewContent,
}

/// The files of one diff with what their fingerprints hashed.
#[derive(Debug, Clone, Default)]
pub(super) struct Stats {
    pub files: Vec<FileStat>,
    pub hashed: Vec<Option<Hashed>>,
}

impl Stats {
    pub(super) fn plain(files: Vec<FileStat>) -> Self {
        let hashed = files.iter().map(|_| None).collect();
        Self { files, hashed }
    }
}

#[derive(Debug, Clone)]
struct PathAttributes {
    encoded: String,
    filter: Option<String>,
    auto_eol: Option<bool>,
    may_convert: bool,
}

struct ConversionConfig {
    digest: String,
    clean_filters: HashSet<String>,
    auto_crlf: bool,
}

#[derive(Debug, Clone, Default)]
struct IndexEntry {
    entry: String,
    lf_index: bool,
}

/// What one request has read so far. The comparisons of a request share it, so reading both never
/// doubles the work on the working tree.
pub(super) struct Cache {
    unreserved: usize,
    contents: HashMap<PathBuf, Option<Arc<Vec<u8>>>>,
    links: HashMap<PathBuf, Option<Arc<Vec<u8>>>>,
    config: Option<Option<Arc<ConversionConfig>>>,
    attributes: HashMap<(OsString, String), Option<PathAttributes>>,
    index: HashMap<(OsString, String), Option<IndexEntry>>,
}

impl Cache {
    /// A group has room to hash each file twice: before the patch and to confirm it afterwards.
    pub(super) fn new(group: usize) -> Self {
        Self {
            unreserved: TOTAL_BYTES.max(group * 2 * MAX_FILE_BYTES),
            contents: HashMap::new(),
            links: HashMap::new(),
            config: None,
            attributes: HashMap::new(),
            index: HashMap::new(),
        }
    }

    fn forget(&mut self) {
        self.contents.clear();
        self.links.clear();
        self.config = None;
        self.attributes.clear();
        self.index.clear();
    }
}

/// How one diff read is fingerprinted.
pub(super) struct Options<'a> {
    pub cwd: &'a Path,
    /// Whether the new side is the working tree.
    pub compares_worktree: bool,
    /// Ask git about the line endings of index blobs: for the first stat of a file read.
    pub probe_eol: bool,
    pub env: Option<&'a EnvChanges>,
}

enum Source {
    Resolved {
        content_tag: String,
        new: NewContent,
    },
    Read(PathBuf),
}

struct Planned {
    old_tag: String,
    status: String,
    source: Source,
}

fn sha256_16(bytes: &[u8]) -> String {
    let mut digest = hex(&Sha256::digest(bytes));
    digest.truncate(16);
    digest
}

fn short(oid: &str) -> &str {
    oid.get(..16).unwrap_or(oid)
}

fn is_zero(oid: &str) -> bool {
    !oid.is_empty() && oid.bytes().all(|b| b == b'0')
}

fn index_key(env: Option<&EnvChanges>) -> OsString {
    env.and_then(|env| {
        env.iter()
            .find(|(name, _)| name == "GIT_INDEX_FILE")
            .and_then(|(_, value)| value.clone())
    })
    .unwrap_or_default()
}

fn chunked_pathspecs(paths: &[String]) -> Vec<Vec<String>> {
    let mut chunks: Vec<Vec<String>> = Vec::new();
    let mut length = 0;
    for path in paths {
        let spec = format!(":(top,literal){path}");
        let units = utf16_len(&spec);
        match chunks.last_mut() {
            Some(chunk) if length + units <= PATHSPEC_CHUNK_UNITS => {
                chunk.push(spec);
                length += units + 1;
            }
            _ => {
                chunks.push(vec![spec]);
                length = units;
            }
        }
    }
    chunks
}

/// The file, inside `cwd`.
fn inside(cwd: &Path, path: &str) -> Option<PathBuf> {
    let full = paths::resolve(cwd, path);
    let root = paths::resolve(cwd, ".");
    (full != root && paths::is_within(&root, &full)).then_some(full)
}

fn parse_attributes(stdout: &str, expected: &[String]) -> Option<HashMap<String, PathAttributes>> {
    if !stdout.is_empty() && !stdout.ends_with('\0') {
        return None;
    }
    let fields: Vec<&str> = match stdout.strip_suffix('\0') {
        Some(fields) => fields.split('\0').collect(),
        None => Vec::new(),
    };
    if !fields.len().is_multiple_of(3) {
        return None;
    }
    let mut entries: HashMap<&str, (Vec<String>, PathAttributes)> = expected
        .iter()
        .map(|path| {
            let empty = PathAttributes {
                encoded: String::new(),
                filter: None,
                auto_eol: None,
                may_convert: false,
            };
            (path.as_str(), (Vec::new(), empty))
        })
        .collect();
    for [path, name, value] in fields.as_chunks::<3>().0 {
        let (encoded, attributes) = entries.get_mut(path)?;
        encoded.push(format!(
            "{}:{name}={}:{value}",
            utf16_len(name),
            utf16_len(value)
        ));
        match *name {
            "ident" | "working-tree-encoding" => attributes.may_convert = true,
            "filter" => {
                attributes.may_convert = true;
                attributes.filter = Some((*value).to_owned());
            }
            "text" => attributes.auto_eol = Some(*value == "auto"),
            "eol" | "crlf" => {
                attributes.auto_eol.get_or_insert(false);
            }
            _ => {}
        }
    }
    Some(
        entries
            .into_iter()
            .map(|(path, (mut encoded, mut attributes))| {
                encoded.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
                attributes.encoded = encoded.join("\0");
                attributes.may_convert |= attributes.auto_eol.is_some();
                (path.to_owned(), attributes)
            })
            .collect(),
    )
}

/// Git's reading of a boolean config value.
fn git_bool(value: Option<&str>) -> bool {
    let Some(value) = value else {
        return true;
    };
    let lower = value.to_ascii_lowercase();
    if matches!(lower.as_str(), "true" | "yes" | "on") {
        return true;
    }
    let number = lower.trim_end_matches(['k', 'm', 'g']);
    number.parse::<i64>().is_ok_and(|number| number != 0)
}

fn parse_config(stdout: &str) -> Option<(HashSet<String>, bool)> {
    let records = stdout.strip_suffix('\0')?;
    let mut auto_crlf = false;
    let mut clean: HashMap<&str, bool> = HashMap::new();
    let mut process: HashMap<&str, bool> = HashMap::new();
    for record in records.split('\0') {
        let (key, value) = match record.split_once('\n') {
            Some((key, value)) => (key, Some(value)),
            None => (record, None),
        };
        if key == "core.autocrlf" {
            auto_crlf = value.is_some_and(|v| v.eq_ignore_ascii_case("input")) || git_bool(value);
        }
        let Some(rest) = key.strip_prefix("filter.") else {
            continue;
        };
        // A valueless key counts as active, so malformed config fails closed; an explicit empty
        // value disables an inherited filter.
        let active = value.is_none_or(|value| !value.is_empty());
        if let Some(name) = rest.strip_suffix(".clean") {
            clean.insert(name, active);
        } else if let Some(name) = rest.strip_suffix(".process") {
            process.insert(name, active);
        }
    }
    let filters = clean
        .into_iter()
        .chain(process)
        .filter(|(_, active)| *active)
        .map(|(name, _)| name.to_owned())
        .collect();
    Some((filters, auto_crlf))
}

fn blob_id(length_of: &[u8], sha256: bool) -> String {
    let header = format!("blob {}\0", length_of.len());
    if sha256 {
        hex(&Sha256::new()
            .chain_update(header)
            .chain_update(length_of)
            .finalize())
    } else {
        hex(&Sha1::new()
            .chain_update(header)
            .chain_update(length_of)
            .finalize())
    }
}

fn crlf_to_lf(bytes: &[u8]) -> Vec<u8> {
    let mut converted = Vec::with_capacity(bytes.len());
    for (at, &byte) in bytes.iter().enumerate() {
        if byte != b'\r' || bytes.get(at + 1) != Some(&b'\n') {
            converted.push(byte);
        }
    }
    converted
}

struct PatchHeader<'a> {
    oids: Option<(&'a str, &'a str)>,
    old_mode: Option<&'a str>,
    new_mode: Option<&'a str>,
    binary: bool,
    hunks: bool,
}

fn parse_header(section: &str) -> PatchHeader<'_> {
    let mut header = PatchHeader {
        oids: None,
        old_mode: None,
        new_mode: None,
        binary: false,
        hunks: false,
    };
    let hex_id =
        |text: &str| !text.is_empty() && text.bytes().all(|b| b"0123456789abcdef".contains(&b));
    let octal = |text: &str| !text.is_empty() && text.bytes().all(|b| (b'0'..=b'7').contains(&b));
    for line in section.split('\n') {
        if line.starts_with("@@") {
            header.hunks = true;
            break;
        }
        if let Some(rest) = line.strip_prefix("index ") {
            let (ids, mode) = match rest.split_once(' ') {
                Some((ids, mode)) => (ids, Some(mode)),
                None => (rest, None),
            };
            if let Some((old, new)) = ids.split_once("..")
                && hex_id(old)
                && hex_id(new)
                && mode.is_none_or(octal)
            {
                header.oids = Some((old, new));
                if mode.is_some() {
                    header.old_mode = mode;
                    header.new_mode = mode;
                }
            }
        } else if let Some(mode) = line.strip_prefix("old mode ").filter(|m| octal(m)) {
            header.old_mode = Some(mode);
        } else if let Some(mode) = line.strip_prefix("new mode ").filter(|m| octal(m)) {
            header.new_mode = Some(mode);
        } else if let Some(mode) = line.strip_prefix("new file mode ").filter(|m| octal(m)) {
            (header.old_mode, header.new_mode) = (Some("000000"), Some(mode));
        } else if let Some(mode) = line.strip_prefix("deleted file mode ").filter(|m| octal(m)) {
            (header.old_mode, header.new_mode) = (Some(mode), Some("000000"));
        } else if line.starts_with("Binary files ") && line.ends_with(" differ") {
            header.binary = true;
        }
    }
    header
}

/// Reads a whole file that fits what was reserved for it plus, if it grew, what is left.
async fn read_bounded(path: &Path, reserved: usize, unreserved: &mut usize) -> Option<Vec<u8>> {
    let available = reserved + *unreserved;
    let allowed = available.min(MAX_FILE_BYTES);
    let mut bytes = Vec::with_capacity(reserved);
    let read = async {
        tokio::fs::File::open(path)
            .await?
            .take(allowed as u64 + 1)
            .read_to_end(&mut bytes)
            .await
    }
    .await;
    let fits = read.is_ok() && bytes.len() <= allowed;
    *unreserved = if fits {
        available - bytes.len()
    } else {
        available - reserved.max(bytes.len()).min(available)
    };
    fits.then_some(bytes)
}

impl CommitDriver {
    /// What decides how git converts file contents; `None` when that cannot be told.
    async fn conversion_config(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<Option<ConversionConfig>, DriverError> {
        // Replace refs change diffed content without changing the ids fingerprints hash.
        if self
            .git
            .environment(&[], "GIT_REPLACE_REF_BASE")
            .is_some_and(|value| !value.is_empty())
        {
            return Ok(None);
        }
        // Only `git config` honors `GIT_CONFIG`; `git diff` reads the full config stack.
        let config = Call::new(
            "GitVcsDriver.getReviewDiffPreview.conversionConfig",
            cwd,
            [
                "config",
                "--includes",
                "--null",
                "--get-regexp",
                r"^(core\.|diff\.|filter\.)",
            ],
        )
        .unset("GIT_CONFIG")
        .allow_failure()
        .max_output(MAX_FILE_BYTES);
        let replacements = Call::new(
            "GitVcsDriver.getReviewDiffPreview.replaceRefs",
            cwd,
            [
                "for-each-ref",
                "--count=1",
                "--format=%(refname)",
                "refs/replace/",
            ],
        );
        let (config, replacements) =
            tokio::join!(self.run(config, cancel), self.run(replacements, cancel));
        let (config, replacements) = match (config, replacements) {
            (Err(DriverError::Cancelled), _) | (_, Err(DriverError::Cancelled)) => {
                return Err(DriverError::Cancelled);
            }
            (Ok(config), Ok(replacements)) => (config, replacements),
            _ => return Ok(None),
        };
        // Git exits 1 when no key matches.
        let answered = config.exit_code == 0 || (config.exit_code == 1 && config.stdout.is_empty());
        if !replacements.stdout.is_empty() || config.stdout_truncated || !answered {
            return Ok(None);
        }
        if config.stdout.is_empty() {
            return Ok(Some(ConversionConfig {
                digest: String::new(),
                clean_filters: HashSet::new(),
                auto_crlf: false,
            }));
        }
        Ok(
            parse_config(&config.stdout).map(|(clean_filters, auto_crlf)| ConversionConfig {
                digest: hex(&Sha256::digest(config.stdout.as_bytes())),
                clean_filters,
                auto_crlf,
            }),
        )
    }

    async fn read_attributes(
        &self,
        cache: &mut Cache,
        options: &Options<'_>,
        wanted: &BTreeSet<String>,
        cancel: &CancellationToken,
    ) -> Result<(), DriverError> {
        let key = index_key(options.env);
        let missing: Vec<String> = wanted
            .iter()
            .filter(|path| {
                !cache
                    .attributes
                    .contains_key(&(key.clone(), (*path).clone()))
            })
            .cloned()
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        let call = Call::new(
            "GitVcsDriver.getReviewDiffPreview.attributes",
            options.cwd,
            ["check-attr", "--all", "-z", "--stdin"],
        )
        .english()
        .env(options.env.map_or(&[][..], Vec::as_slice))
        .stdin(
            missing
                .iter()
                .flat_map(|path| [path.as_str(), "\0"])
                .collect::<String>(),
        )
        .allow_failure()
        .max_output(METADATA_MAX_OUTPUT_BYTES);
        let found = match self.run(call, cancel).await {
            Ok(output) => {
                let unreadable = output.stderr.split('\n').any(|line| {
                    line.to_ascii_lowercase()
                        .starts_with("warning: unable to access ")
                });
                (output.exit_code == 0 && !output.stdout_truncated && !unreadable)
                    .then(|| parse_attributes(&output.stdout, &missing))
                    .flatten()
            }
            Err(DriverError::Cancelled) => return Err(DriverError::Cancelled),
            Err(_) => None,
        };
        for path in missing {
            let attributes = found.as_ref().and_then(|found| found.get(&path).cloned());
            cache.attributes.insert((key.clone(), path), attributes);
        }
        Ok(())
    }

    /// Index entries (`mode oid stage` per stage, empty when absent): git's automatic CRLF
    /// conversion keeps CRLF when the index entry already has it. With `eol`, `lf_index` says the
    /// only entry is a regular stage-0 blob without CRLF.
    async fn index_stages(
        &self,
        options: &Options<'_>,
        wanted: &[String],
        eol: bool,
        cancel: &CancellationToken,
    ) -> Result<Option<HashMap<String, IndexEntry>>, DriverError> {
        let mut entries: HashMap<String, IndexEntry> = wanted
            .iter()
            .map(|path| (path.clone(), IndexEntry::default()))
            .collect();
        for chunk in chunked_pathspecs(wanted) {
            let mut args = vec!["ls-files", "--stage"];
            if eol {
                args.push("--eol");
            }
            args.extend(["-z", "--"]);
            let mut call = Call::new(
                "GitVcsDriver.getReviewDiffPreview.indexEntries",
                options.cwd,
                args,
            )
            .args_from(&chunk)
            .env(options.env.map_or(&[][..], Vec::as_slice))
            .allow_failure()
            .max_output(METADATA_MAX_OUTPUT_BYTES);
            if eol {
                // `--eol` reads the index blob; a missing one must not be fetched for this.
                call = call.var("GIT_NO_LAZY_FETCH", "1");
            }
            let output = match self.run(call, cancel).await {
                Ok(output) => output,
                Err(DriverError::Cancelled) => return Err(DriverError::Cancelled),
                Err(_) => return Ok(None),
            };
            if output.exit_code != 0 || output.stdout_truncated {
                return Ok(None);
            }
            for record in output
                .stdout
                .split('\0')
                .filter(|record| !record.is_empty())
            {
                let Some((stage, rest)) = record.split_once('\t') else {
                    return Ok(None);
                };
                let (info, path) = if eol {
                    match rest.split_once('\t') {
                        Some((info, path)) => (info, path),
                        None => return Ok(None),
                    }
                } else {
                    ("", rest)
                };
                // A literal pathspec also matches entries below a directory of that name.
                let Some(current) = entries.get_mut(path) else {
                    continue;
                };
                let regular = stage.ends_with(" 0")
                    && (stage.starts_with("100644 ") || stage.starts_with("100755 "));
                // Missing blobs can also report `i/none`; only the known empty blob passes.
                current.lf_index = eol
                    && current.entry.is_empty()
                    && regular
                    && (info.starts_with("i/lf ")
                        || EMPTY_BLOBS
                            .iter()
                            .any(|blob| stage.ends_with(&format!(" {blob} 0"))));
                current.entry.push_str(stage);
                current.entry.push(';');
            }
        }
        Ok(Some(entries))
    }

    fn plan(
        cache: &Cache,
        options: &Options<'_>,
        file: &FileStat,
        meta: &RawMeta,
    ) -> Option<Planned> {
        // Worktree gitlinks can report a commit id even while dirty, so clients re-read them.
        if meta.new_mode == "160000" && (options.compares_worktree || is_zero(&meta.new_oid)) {
            return None;
        }
        let full = inside(options.cwd, &file.path)?;
        if let Some(previous) = &file.previous_path {
            inside(options.cwd, previous)?;
        }
        // Rename detection hashes an added worktree file only when the diff also deletes one, so
        // its id depends on the rest of the diff; the worktree file is hashed instead.
        let from_worktree =
            is_zero(&meta.new_oid) || (options.compares_worktree && meta.status == "A");
        let source = if meta.new_mode == "000000" || !from_worktree {
            Source::Resolved {
                content_tag: short(&meta.new_oid).to_owned(),
                new: NewContent::Blob(meta.new_oid.clone()),
            }
        } else if meta.new_mode == "120000" {
            let target = cache.links.get(&full).cloned().unwrap_or_else(|| {
                std::fs::read_link(&full)
                    .ok()
                    .map(|target| Arc::new(target.to_string_lossy().into_owned().into_bytes()))
            });
            let target = target?;
            Source::Resolved {
                content_tag: format!("link-{}", sha256_16(&target)),
                new: NewContent::Worktree {
                    bytes: target,
                    filter_path: None,
                    lf_index: false,
                },
            }
        } else {
            Source::Read(full)
        };
        Some(Planned {
            old_tag: format!(
                "{}:{}:{}",
                meta.old_mode,
                meta.new_mode,
                short(&meta.old_oid)
            ),
            status: meta.status.clone(),
            source,
        })
    }

    /// The files of `parsed`, each with a fingerprint where everything it depends on is known.
    pub(super) async fn attach_fingerprints(
        &self,
        cache: &mut Cache,
        parsed: &Numstat,
        options: &Options<'_>,
        file_read: Option<usize>,
        cancel: &CancellationToken,
    ) -> Result<Stats, DriverError> {
        let mut stats = Stats::plain(parsed.files.clone());
        let mut planned: Vec<Option<Planned>> = parsed
            .files
            .iter()
            .map(|file| {
                let meta = parsed.raw.get(&file.path)?;
                Self::plan(cache, options, file, meta)
            })
            .collect();

        // Effective attributes and conversion config are part of the identity, so changing them
        // invalidates cached patches.
        let wanted: BTreeSet<String> = parsed
            .files
            .iter()
            .zip(&planned)
            .filter(|(_, planned)| planned.is_some())
            .flat_map(|(file, _)| std::iter::once(&file.path).chain(&file.previous_path))
            .cloned()
            .collect();
        if wanted.is_empty() {
            return Ok(stats);
        }
        let config = match &cache.config {
            Some(config) => config.clone(),
            None => {
                let config = self
                    .conversion_config(options.cwd, cancel)
                    .await?
                    .map(Arc::new);
                cache.config = Some(config.clone());
                config
            }
        };
        self.read_attributes(cache, options, &wanted, cancel)
            .await?;
        let Some(config) = config else {
            return Ok(stats);
        };
        let key = index_key(options.env);

        struct Conversion {
            payload: String,
            encoded: bool,
            auto_eol: bool,
            may_convert: bool,
        }
        let mut conversions = Vec::with_capacity(planned.len());
        for (file, planned) in parsed.files.iter().zip(&mut planned) {
            let conversion = planned.as_ref().and_then(|planned| {
                let attributes = |path: &String| {
                    cache
                        .attributes
                        .get(&(key.clone(), path.clone()))
                        .and_then(Option::as_ref)
                };
                let own = attributes(&file.path)?;
                let previous = match &file.previous_path {
                    Some(previous) => Some(attributes(previous)?),
                    None => None,
                };
                // External clean filters run scripts whose edits change neither the bytes, the
                // attributes nor the config.
                if !matches!(planned.source, Source::Resolved { .. })
                    && own
                        .filter
                        .as_ref()
                        .is_some_and(|filter| config.clean_filters.contains(filter))
                {
                    return None;
                }
                let mut payload = format!("cfg:{}\0p:{}", config.digest, own.encoded);
                if let Some(previous) = previous {
                    payload.push_str("\0prev:");
                    payload.push_str(&previous.encoded);
                }
                Some(Conversion {
                    payload,
                    encoded: own.encoded.contains(":working-tree-encoding="),
                    auto_eol: own.auto_eol.unwrap_or(config.auto_crlf),
                    may_convert: own.may_convert || config.auto_crlf,
                })
            });
            if conversion.is_none() {
                *planned = None;
            }
            conversions.push(conversion);
        }

        // The shared byte budget is allotted in file order; a file past it has no fingerprint.
        let mut reservations: Vec<Option<usize>> = Vec::with_capacity(planned.len());
        let mut reserved_paths = HashSet::new();
        for planned in &mut planned {
            let mut reservation = None;
            if let Some(Planned {
                source: Source::Read(full),
                ..
            }) = planned
                && !cache.contents.contains_key(full)
                && !reserved_paths.contains(full)
            {
                let size = tokio::fs::metadata(&full).await.ok().and_then(|info| {
                    let size = usize::try_from(info.len()).ok()?;
                    (info.is_file() && size <= MAX_FILE_BYTES && size <= cache.unreserved)
                        .then_some(size)
                });
                match size {
                    Some(size) => {
                        cache.unreserved -= size;
                        reserved_paths.insert(full.clone());
                        reservation = Some(size);
                    }
                    None => *planned = None,
                }
            }
            reservations.push(reservation);
        }
        let mut contents: Vec<Option<Arc<Vec<u8>>>> = Vec::with_capacity(planned.len());
        for (planned, reservation) in planned.iter().zip(reservations) {
            let Some(Planned {
                source: Source::Read(full),
                ..
            }) = planned
            else {
                contents.push(None);
                continue;
            };
            if let Some(reserved) = reservation {
                let read = read_bounded(full, reserved, &mut cache.unreserved)
                    .await
                    .map(Arc::new);
                cache.contents.insert(full.clone(), read);
            }
            contents.push(cache.contents.get(full).cloned().flatten());
        }

        // Git consults the index for automatic CRLF conversion only. A working-tree encoding can
        // introduce CR while decoding, before git normalizes newlines.
        let mut index_paths = BTreeSet::new();
        let mut probe_eol = false;
        let hashing = planned.iter().flatten().count();
        for ((file, conversion), content) in parsed.files.iter().zip(&conversions).zip(&contents) {
            let (Some(conversion), Some(content)) = (conversion, content) else {
                continue;
            };
            if !content.contains(&b'\r') && !conversion.encoded {
                continue;
            }
            index_paths.insert(file.path.clone());
            probe_eol |= options.probe_eol
                && file_read.is_some_and(|group| group > 1 || hashing == 1)
                && !parsed.binary.contains(&file.path)
                && conversion.auto_eol
                && content.windows(2).any(|pair| pair == b"\r\n");
        }
        let index_paths: Vec<String> = index_paths.into_iter().collect();
        let index: Option<HashMap<String, IndexEntry>> = if probe_eol {
            self.index_stages(options, &index_paths, true, cancel)
                .await?
        } else {
            let missing: Vec<String> = index_paths
                .iter()
                .filter(|path| !cache.index.contains_key(&(key.clone(), (*path).clone())))
                .cloned()
                .collect();
            if !missing.is_empty() {
                let found = self.index_stages(options, &missing, false, cancel).await?;
                for path in missing {
                    let entry = found.as_ref().and_then(|found| found.get(&path).cloned());
                    cache.index.insert((key.clone(), path), entry);
                }
            }
            Some(
                index_paths
                    .iter()
                    .filter_map(|path| {
                        let entry = cache.index.get(&(key.clone(), path.clone()))?.clone()?;
                        Some((path.clone(), entry))
                    })
                    .collect(),
            )
        };

        for (at, ((planned, conversion), content)) in planned
            .into_iter()
            .zip(conversions)
            .zip(contents)
            .enumerate()
        {
            let (Some(planned), Some(conversion)) = (planned, conversion) else {
                continue;
            };
            let file = &mut stats.files[at];
            let (content_tag, new, index_entry) = match planned.source {
                Source::Resolved { content_tag, new } => (content_tag, new, IndexEntry::default()),
                Source::Read(_) => {
                    let Some(bytes) = content else {
                        continue;
                    };
                    let entry = if index_paths.binary_search(&file.path).is_ok() {
                        match index.as_ref().and_then(|index| index.get(&file.path)) {
                            Some(entry) => entry.clone(),
                            None => continue,
                        }
                    } else {
                        IndexEntry::default()
                    };
                    (
                        format!("wt-{}", sha256_16(&bytes)),
                        NewContent::Worktree {
                            bytes,
                            filter_path: conversion.may_convert.then(|| file.path.clone()),
                            lf_index: entry.lf_index,
                        },
                        entry,
                    )
                }
            };
            let mut payload = conversion.payload;
            if !index_entry.entry.is_empty() {
                payload.push_str("\0idx:");
                payload.push_str(&index_entry.entry);
            }
            file.fingerprint = Some(format!(
                "{}:{content_tag}-{}:{}",
                planned.old_tag,
                sha256_16(payload.as_bytes()),
                planned.status
            ));
            if file_read.is_some()
                && let Some(meta) = parsed.raw.get(&file.path)
            {
                stats.hashed[at] = Some(Hashed {
                    meta: meta.clone(),
                    binary: parsed.binary.contains(&file.path),
                    new,
                });
            }
        }
        Ok(stats)
    }

    /// Whether a patch section diffed exactly the blobs and modes a fingerprint hashed. Git prints
    /// them in the section header, which a pure rename without a mode change omits.
    async fn patch_shows(
        &self,
        options: &Options<'_>,
        hashed: &Hashed,
        section: &str,
        cancel: &CancellationToken,
    ) -> Result<bool, DriverError> {
        let header = parse_header(section);
        let meta = &hashed.meta;
        if header.binary != hashed.binary || (header.oids.is_none() && header.hunks) {
            return Ok(false);
        }
        // No mode in the header: git saw the same mode on both sides.
        let modes = match (header.old_mode, header.new_mode) {
            (None, None) => (Some(meta.old_mode.as_str()), Some(meta.old_mode.as_str())),
            modes => modes,
        };
        if modes != (Some(meta.old_mode.as_str()), Some(meta.new_mode.as_str())) {
            return Ok(false);
        }
        let (old_oid, new_oid) = header
            .oids
            .unwrap_or((meta.old_oid.as_str(), meta.old_oid.as_str()));
        if old_oid != meta.old_oid {
            return Ok(false);
        }
        let (bytes, filter_path, lf_index) = match &hashed.new {
            NewContent::Blob(oid) => return Ok(new_oid == oid),
            NewContent::Worktree {
                bytes,
                filter_path,
                lf_index,
            } => (bytes, filter_path, *lf_index),
        };
        let sha256 = new_oid.len() == 64;
        let raw = blob_id(bytes, sha256) == new_oid;
        let Some(filter_path) = filter_path else {
            return Ok(raw);
        };
        if !raw && (!lf_index || hashed.binary) {
            return Ok(false);
        }
        let path = format!("--path={filter_path}");
        let call = Call::new(
            "GitVcsDriver.getReviewDiffPreview.hashObject",
            options.cwd,
            ["hash-object", &path, "--stdin"],
        )
        .stdin(bytes.to_vec())
        .env(options.env.map_or(&[][..], Vec::as_slice))
        .allow_failure()
        .max_output(1_024);
        let filtered = match self.run(call, cancel).await {
            Ok(output) if output.exit_code == 0 => output.stdout,
            Err(DriverError::Cancelled) => return Err(DriverError::Cancelled),
            _ => String::new(),
        };
        if crate::text::js_trim(&filtered) != new_oid {
            return Ok(false);
        }
        // Automatic conversion keeps CRLF when the index already has it, so the only change left
        // to prove is newline normalization.
        Ok(raw || blob_id(&crlf_to_lf(bytes), sha256) == new_oid)
    }

    /// A file read's patch reads the repository again after its stat. A fingerprint stays only
    /// when the patch's header shows git diffed the hashed content and `restat`, with nothing
    /// cached, still agrees, so clients re-read the rest.
    pub(super) async fn shown_by_patch(
        &self,
        options: &Options<'_>,
        stats: &Stats,
        patch: &str,
        cancel: &CancellationToken,
    ) -> Result<Vec<bool>, DriverError> {
        let sections = split_patch(patch);
        let mut shown = Vec::with_capacity(stats.files.len());
        for (file, hashed) in stats.files.iter().zip(&stats.hashed) {
            let section = file
                .fingerprint
                .as_ref()
                .and_then(|_| sections.iter().find(|s| section_names_file(s, file)));
            shown.push(match (section, hashed) {
                (Some(section), Some(hashed)) => {
                    self.patch_shows(options, hashed, section, cancel).await?
                }
                _ => false,
            });
        }
        Ok(shown)
    }
}

impl Cache {
    /// Whether any fingerprinted file has a section in `patch`; if so the reads are forgotten, so
    /// the next stat looks again.
    pub(super) fn forget_if_shown(&mut self, files: &[FileStat], patch: &str) -> bool {
        let sections = split_patch(patch);
        let shown = files.iter().any(|file| {
            file.fingerprint.is_some() && sections.iter().any(|s| section_names_file(s, file))
        });
        if shown {
            self.forget();
        }
        shown
    }
}
