//! Wraps a script so that the shell prints a line with its exit code when it has ended, whatever
//! the script does: exit, throw, or fail to parse.

use crate::project::with_returns;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CompletionShell {
    Posix,
    Fish,
    Nushell,
    PowerShell,
}

impl CompletionShell {
    /// `None` for cmd.exe, which cannot tell when a script has ended.
    pub(crate) fn of(shell: &str) -> Option<Self> {
        let name = shell
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(shell)
            .to_lowercase();
        match name.strip_suffix(".exe").unwrap_or(&name) {
            "cmd" => None,
            "fish" => Some(Self::Fish),
            "nu" => Some(Self::Nushell),
            "pwsh" | "pwsh-preview" | "powershell" => Some(Self::PowerShell),
            _ => Some(Self::Posix),
        }
    }
}

/// What the shell prints before the exit code. The token is new for every run, so a script
/// cannot print it by accident or on purpose.
pub(crate) fn sentinel(token: &str) -> String {
    format!("__VANISH_SETUP_DONE___{token}:")
}

/// Where PowerShell on Windows finds its wrapped script, in numbered parts.
const SCRIPT_ENV: &str = "VANISH_SETUP_SCRIPT_";
/// UTF-16 units; Windows allows a variable 32,767 of them.
const SCRIPT_ENV_MAX: usize = 30_000;

/// Variables a shell needs before it starts, whichever it will be.
pub(crate) fn script_env(command: &str, sentinel: &str) -> Vec<(String, String)> {
    if !cfg!(windows) {
        return Vec::new();
    }
    let mut parts = vec![String::new()];
    let mut units = 0;
    for char in powershell(&with_returns(command), sentinel).chars() {
        units += char.len_utf16();
        if units > SCRIPT_ENV_MAX {
            parts.push(String::new());
            units = char.len_utf16();
        }
        if let Some(part) = parts.last_mut() {
            part.push(char);
        }
    }
    parts
        .into_iter()
        .enumerate()
        .map(|(number, part)| (format!("{SCRIPT_ENV}{number}"), part))
        .collect()
}

/// Without PSReadLine (a screen reader is on, or the module is missing) PowerShell waits for an
/// empty line after a command of several lines. An Enter more would answer a question of the
/// script, so the typed command is one short line.
fn powershell_from_env(command: &str, sentinel: &str) -> String {
    let parts: Vec<String> = script_env(command, sentinel)
        .into_iter()
        .map(|(name, _)| format!("$env:{name}"))
        .collect();
    format!(". ([scriptblock]::Create({}))", parts.join(" + "))
}

/// The lines to type, separated by CR.
pub(crate) fn wrap(command: &str, shell: CompletionShell, sentinel: &str) -> String {
    let body = with_returns(command);
    match shell {
        CompletionShell::Posix => posix(command, sentinel),
        CompletionShell::Fish => {
            format!("begin\r{body}\rend; printf '\\n{sentinel}%s\\n' $status")
        }
        CompletionShell::PowerShell if cfg!(windows) => powershell_from_env(command, sentinel),
        CompletionShell::PowerShell => powershell(&body, sentinel),
        CompletionShell::Nushell => nushell(command, sentinel),
    }
}

/// Input typed before a line editor reads it is capped below 1 KiB a line on Linux.
const POSIX_MAX_LINE_BYTES: usize = 1_023;
const POSIX_APPEND: &str = "__vanish_command=\"$__vanish_command\"";

fn encode_posix(char: char, encoded: &mut String) {
    match char {
        '\'' => encoded.push_str("'\\''"),
        '\\' | '\0'..='\x1f' | '\x7f' => {
            encoded.push_str(&format!("\\0{:03o}", u32::from(char)));
        }
        _ => encoded.push(char),
    }
}

/// Line editors run each submitted line on its own, so every line is a complete command.
fn posix(command: &str, sentinel: &str) -> String {
    let command = command.replace("\r\n", "\n");
    // The `_` suffix keeps trailing newlines; the subshell contains exits and syntax errors.
    let evaluate = |payload: &str| {
        format!(
            "( __vanish_command=$(printf '%b_' {payload}); eval \"${{__vanish_command%_}}\" ); \
             printf '\\n{sentinel}%s\\n' \"$?\""
        )
    };
    let mut encoded = String::new();
    command.chars().for_each(|c| encode_posix(c, &mut encoded));
    let inline = evaluate(&format!("'{encoded}'"));
    // A space before and a CR after.
    if inline.len() + 2 <= POSIX_MAX_LINE_BYTES {
        return inline;
    }
    let max_chunk = POSIX_MAX_LINE_BYTES - POSIX_APPEND.len() - 4;
    let mut lines = Vec::new();
    let mut prefix = "__vanish_command=";
    let mut chunk = String::new();
    let mut piece = String::new();
    for char in command.chars() {
        piece.clear();
        encode_posix(char, &mut piece);
        if chunk.len() + piece.len() > max_chunk {
            lines.push(format!("{prefix}'{chunk}'"));
            prefix = POSIX_APPEND;
            chunk.clear();
        }
        chunk.push_str(&piece);
    }
    lines.push(format!("{prefix}'{chunk}'"));
    lines.push(format!(
        "{}; unset __vanish_command",
        evaluate("\"$__vanish_command\"")
    ));
    // The leading space keeps every line out of the history, as it does for a short command.
    lines.join("\r ")
}

fn powershell(body: &str, sentinel: &str) -> String {
    let mut script = String::from("\r");
    for char in body.chars() {
        // PowerShell also reads typographic apostrophes as single quotes.
        if matches!(char, '\'' | '\u{2018}'..='\u{201b}') {
            script.push(char);
        }
        script.push(char);
    }
    script.push('\r');
    [
        // Programs of the script have no use for it.
        &format!("Remove-Item Env:{SCRIPT_ENV}*"),
        &format!(
            "$global:LASTEXITCODE = $null; $global:__vanish_ok = $null; $__vanish_s = '{script}'"
        ),
        // Parsed at run time: a syntax error or a throw would otherwise drop the sentinel. Only
        // the script itself sees its `$?`, so it is recorded at the end of its last block. A
        // native success leaves `$LASTEXITCODE` at 0 through a later cmdlet failure, so a zero
        // code defers to `$?`.
        "try { $__vanish_a = [scriptblock]::Create($__vanish_s).Ast; \
         $__vanish_e = @($__vanish_a.EndBlock, $__vanish_a.ProcessBlock, $__vanish_a.BeginBlock) \
         | Where-Object { $_ } | Select-Object -First 1; \
         if ($__vanish_e) { $__vanish_s = $__vanish_s.Insert($__vanish_e.Extent.EndOffset \
         - [int](-not $__vanish_e.Unnamed), [char]13 + '$global:__vanish_ok = $?' + [char]13) }; \
         & ([scriptblock]::Create($__vanish_s)); \
         $__vanish_c = if ($LASTEXITCODE) { $LASTEXITCODE } \
         elseif ($false -eq $__vanish_ok) { 1 } else { 0 } } \
         catch { $_ | Out-Host; $__vanish_c = 1 }",
        &format!("Write-Host \"{sentinel}$__vanish_c\""),
    ]
    .join("; ")
}

fn nushell(command: &str, sentinel: &str) -> String {
    let mut escaped = String::new();
    for char in command.chars() {
        match char {
            '"' | '\\' => {
                escaped.push('\\');
                escaped.push(char);
            }
            '\0'..='\x1f' => escaped.push_str(&format!("\\u{{{:x}}}", u32::from(char))),
            _ => escaped.push(char),
        }
    }
    // Nu resolves imports before it runs cd, so the script is a file sourced from the worktree.
    [
        "$env.LAST_EXIT_CODE = 0",
        "let __vanish_f = try { mktemp --tmpdir-path $env.VANISH_WORKTREE_PATH --suffix .nu \
         .vanish-setup-XXXXXXXX } catch {|e| print -e $e.msg; null }",
        &format!(
            "if $__vanish_f == null {{ $env.LAST_EXIT_CODE = 1 }} else {{ try {{ \
             [$\"rm --permanent ($__vanish_f | to nuon)\" \"{escaped}\"] | str join (char newline) \
             | save --force --raw $__vanish_f; ^$nu.current-exe --login --commands \
             $\"cd $env.VANISH_WORKTREE_PATH; source ($__vanish_f | to nuon)\" }} catch {{|e| \
             if $e != null and $e.exit_code? == null {{ print -e $e.msg }}; \
             if $env.LAST_EXIT_CODE == 0 {{ $env.LAST_EXIT_CODE = 1 }} }} }}"
        ),
        "let __vanish_c = $env.LAST_EXIT_CODE",
        "try { if $__vanish_f != null and ($__vanish_f | path exists) { rm --permanent $__vanish_f } } \
         catch {|e| print -e $e.msg }",
        &format!("print $\"\\n{sentinel}($__vanish_c)\""),
    ]
    .join("; ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_script_is_typed_in_lines_a_terminal_accepts() {
        let command = format!("echo '{}'\n", "é\\".repeat(700));
        let wrapped = wrap(&command, CompletionShell::Posix, "S:");
        let lines: Vec<&str> = wrapped.split('\r').collect();
        assert!(lines.len() > 3);
        for line in &lines {
            assert!(line.len() + 2 <= POSIX_MAX_LINE_BYTES + 1, "{}", line.len());
        }
        assert!(lines[1..].iter().all(|line| line.starts_with(' ')));
    }

    #[test]
    fn knows_shells_by_their_file_name() {
        use CompletionShell as Shell;
        let of = Shell::of;
        assert_eq!(of("C:\\Windows\\System32\\cmd.exe"), None);
        assert_eq!(
            of("C:\\Program Files\\Git\\bin\\bash.exe"),
            Some(Shell::Posix)
        );
        assert_eq!(of("PowerShell.EXE"), Some(Shell::PowerShell));
        assert_eq!(of("/opt/homebrew/bin/fish"), Some(Shell::Fish));
    }
}
