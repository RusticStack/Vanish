//! Per-file content identities: what was diffed and everything that could change how git diffed
//! it, so a client can keep a patch it already has.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sha2::{Digest, Sha256};
use tokio::io::AsyncReadExt as _;
use tokio_util::sync::CancellationToken;

use super::patch::{Numstat, RawMeta};
use super::types::FileStat;
use super::untracked::METADATA_MAX_OUTPUT_BYTES;
use crate::exec::{Call, CommitDriver, DriverError};
use crate::git::EnvChanges;
use crate::paths;
use crate::text::{hex, utf16_len};

const MAX_FILE_BYTES: usize = 128 * 1024;
const TOTAL_BYTES: usize = 1024 * 1024;
const PATHSPEC_CHUNK_UNITS: usize = 8_000;

#[derive(Debug, Clone)]
struct PathAttributes {
    encoded: String,
    filter: Option<String>,
}

struct ConversionConfig {
    digest: String,
    clean_filters: HashSet<String>,
}

/// What one request has read so far. The comparisons of a request share it, so reading both never
/// doubles the work on the working tree.
pub(super) struct Cache {
    unreserved: usize,
    contents: HashMap<PathBuf, Option<Arc<Vec<u8>>>>,
    config: Option<Option<Arc<ConversionConfig>>>,
    attributes: HashMap<(OsString, String), Option<PathAttributes>>,
    /// `mode oid stage` per stage, empty when absent.
    index: HashMap<(OsString, String), Option<String>>,
}

impl Cache {
    pub(super) fn new() -> Self {
        Self {
            unreserved: TOTAL_BYTES,
            contents: HashMap::new(),
            config: None,
            attributes: HashMap::new(),
            index: HashMap::new(),
        }
    }
}

/// How one diff read is fingerprinted.
pub(super) struct Options<'a> {
    pub cwd: &'a Path,
    /// Whether the new side is the working tree.
    pub compares_worktree: bool,
    pub env: Option<&'a EnvChanges>,
}

enum Source {
    /// The tag of its content.
    Resolved(String),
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
        if *name == "filter" {
            attributes.filter = Some((*value).to_owned());
        }
    }
    Some(
        entries
            .into_iter()
            .map(|(path, (mut encoded, mut attributes))| {
                encoded.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
                attributes.encoded = encoded.join("\0");
                (path.to_owned(), attributes)
            })
            .collect(),
    )
}

/// The names of the active filters.
fn parse_config(stdout: &str) -> Option<HashSet<String>> {
    let records = stdout.strip_suffix('\0')?;
    let mut clean: HashMap<&str, bool> = HashMap::new();
    let mut process: HashMap<&str, bool> = HashMap::new();
    for record in records.split('\0') {
        let (key, value) = match record.split_once('\n') {
            Some((key, value)) => (key, Some(value)),
            None => (record, None),
        };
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
    Some(filters)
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
            }));
        }
        Ok(
            parse_config(&config.stdout).map(|clean_filters| ConversionConfig {
                digest: hex(&Sha256::digest(config.stdout.as_bytes())),
                clean_filters,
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
    /// conversion keeps CRLF when the index entry already has it.
    async fn index_stages(
        &self,
        options: &Options<'_>,
        wanted: &[String],
        cancel: &CancellationToken,
    ) -> Result<Option<HashMap<String, String>>, DriverError> {
        let mut entries: HashMap<String, String> = wanted
            .iter()
            .map(|path| (path.clone(), String::new()))
            .collect();
        for chunk in chunked_pathspecs(wanted) {
            let call = Call::new(
                "GitVcsDriver.getReviewDiffPreview.indexEntries",
                options.cwd,
                ["ls-files", "--stage", "-z", "--"],
            )
            .args_from(&chunk)
            .env(options.env.map_or(&[][..], Vec::as_slice))
            .allow_failure()
            .max_output(METADATA_MAX_OUTPUT_BYTES);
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
                let Some((stage, path)) = record.split_once('\t') else {
                    return Ok(None);
                };
                // A literal pathspec also matches entries below a directory of that name.
                if let Some(entry) = entries.get_mut(path) {
                    entry.push_str(stage);
                    entry.push(';');
                }
            }
        }
        Ok(Some(entries))
    }

    fn plan(options: &Options<'_>, file: &FileStat, meta: &RawMeta) -> Option<Planned> {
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
            Source::Resolved(short(&meta.new_oid).to_owned())
        } else if meta.new_mode == "120000" {
            let target = std::fs::read_link(&full).ok()?;
            let target = target.to_string_lossy();
            Source::Resolved(format!("link-{}", sha256_16(target.as_bytes())))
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
        cancel: &CancellationToken,
    ) -> Result<Vec<FileStat>, DriverError> {
        let mut files = parsed.files.clone();
        let mut planned: Vec<Option<Planned>> = files
            .iter()
            .map(|file| Self::plan(options, file, parsed.raw.get(&file.path)?))
            .collect();

        // Effective attributes and conversion config are part of the identity, so changing them
        // invalidates cached patches.
        let wanted: BTreeSet<String> = files
            .iter()
            .zip(&planned)
            .filter(|(_, planned)| planned.is_some())
            .flat_map(|(file, _)| std::iter::once(&file.path).chain(&file.previous_path))
            .cloned()
            .collect();
        if wanted.is_empty() {
            return Ok(files);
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
            return Ok(files);
        };
        let key = index_key(options.env);

        struct Conversion {
            payload: String,
            encoded: bool,
        }
        let mut conversions = Vec::with_capacity(planned.len());
        for (file, planned) in files.iter().zip(&mut planned) {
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
                if matches!(planned.source, Source::Read(_))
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
        for ((file, conversion), content) in files.iter().zip(&conversions).zip(&contents) {
            let (Some(conversion), Some(content)) = (conversion, content) else {
                continue;
            };
            if content.contains(&b'\r') || conversion.encoded {
                index_paths.insert(file.path.clone());
            }
        }
        let missing: Vec<String> = index_paths
            .iter()
            .filter(|path| !cache.index.contains_key(&(key.clone(), (*path).clone())))
            .cloned()
            .collect();
        if !missing.is_empty() {
            let found = self.index_stages(options, &missing, cancel).await?;
            for path in missing {
                let entry = found.as_ref().and_then(|found| found.get(&path).cloned());
                cache.index.insert((key.clone(), path), entry);
            }
        }

        for (((file, planned), conversion), content) in
            files.iter_mut().zip(planned).zip(conversions).zip(contents)
        {
            let (Some(planned), Some(conversion)) = (planned, conversion) else {
                continue;
            };
            let mut payload = conversion.payload;
            let content_tag = match planned.source {
                Source::Resolved(content_tag) => content_tag,
                Source::Read(_) => {
                    let Some(bytes) = content else {
                        continue;
                    };
                    if index_paths.contains(&file.path) {
                        let entry = cache.index.get(&(key.clone(), file.path.clone()));
                        let Some(Some(entry)) = entry else {
                            continue;
                        };
                        if !entry.is_empty() {
                            payload.push_str("\0idx:");
                            payload.push_str(entry);
                        }
                    }
                    format!("wt-{}", sha256_16(&bytes))
                }
            };
            file.fingerprint = Some(format!(
                "{}:{content_tag}-{}:{}",
                planned.old_tag,
                sha256_16(payload.as_bytes()),
                planned.status
            ));
        }
        Ok(files)
    }
}
