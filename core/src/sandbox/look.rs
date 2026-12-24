//! Root commands that only look at names, sizes and dates.
//!
//! They run without asking the owner, so a command counts only when every word of it
//! is understood here. None of them prints what is inside a file: root can read
//! passwords and other people's files.

/// Everything `find` may test or print. Its actions that run, delete or write are left out.
const FIND: &[&str] = &[
    "-H", "-L", "-P", "-a", "-amin", "-and", "-atime", "-cmin", "-ctime", "-daystart", "-depth",
    "-empty", "-fstype", "-gid", "-group", "-iname", "-inum", "-ipath", "-iregex", "-links", "-ls",
    "-maxdepth", "-mindepth", "-mmin", "-mount", "-mtime", "-name", "-newer", "-newermt",
    "-nogroup", "-not", "-nouser", "-o", "-or", "-path", "-perm", "-print", "-print0", "-printf",
    "-prune", "-readable", "-regex", "-samefile", "-size", "-type", "-uid", "-user", "-writable",
    "-xdev",
];

pub(super) fn only_looks(argv: &[&str]) -> bool {
    match argv {
        ["/bin/bash" | "bash" | "/bin/sh" | "sh", "-lc" | "-c", script] => {
            split(script).is_some_and(|commands| {
                !commands.is_empty()
                    && commands.iter().all(|command| {
                        let words: Vec<&str> = command.words.iter().map(String::as_str).collect();
                        if command.piped {
                            filters(&words)
                        } else {
                            looks(&words)
                        }
                    })
            })
        }
        _ => looks(argv),
    }
}

fn looks(words: &[&str]) -> bool {
    let [name, args @ ..] = words else {
        return false;
    };
    match *name {
        "cd" | "df" | "echo" | "ls" | "stat" | "true" => true,
        // Its lists of files and patterns come from a file, which errors would print.
        "du" => !args.iter().any(|arg| {
            arg.starts_with("--f")
                || arg.starts_with("--exclude-")
                || !arg.starts_with("--") && arg.starts_with('-') && arg.contains('X')
        }),
        "find" => args
            .iter()
            .all(|arg| !arg.starts_with('-') || is_number(arg) || FIND.contains(arg)),
        _ => false,
    }
}

/// A command that shortens or sorts what another one printed, and names no file.
fn filters(words: &[&str]) -> bool {
    let [name, args @ ..] = words else {
        return false;
    };
    match *name {
        "head" | "tail" => flags(args, "q", 'n'),
        "sort" => flags(args, "bfghMnruV", 'k'),
        "wc" => args.iter().all(|arg| *arg == "-l"),
        "grep" => {
            let (options, patterns): (Vec<&str>, Vec<&str>) =
                args.iter().partition(|arg| arg.starts_with('-'));
            patterns.len() == 1
                && options.iter().all(|option| {
                    option.len() > 1 && option[1..].chars().all(|flag| "EFcinovwx".contains(flag))
                })
        }
        _ => false,
    }
}

/// Only `plain` flags, digits as in `head -20`, and `valued` followed by a number.
fn flags(args: &[&str], plain: &str, valued: char) -> bool {
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let Some(flags) = arg.strip_prefix('-') else {
            return false;
        };
        let (flags, value) = match flags.split_once(valued) {
            Some((flags, "")) => (flags, args.next().copied()),
            Some((flags, value)) => (flags, Some(value)),
            None => (flags, Some("0")),
        };
        if !value.is_some_and(is_number)
            || !flags
                .chars()
                .all(|flag| flag.is_ascii_digit() || plain.contains(flag))
        {
            return false;
        }
    }
    true
}

fn is_number(value: &str) -> bool {
    value
        .strip_prefix(['-', '+'])
        .unwrap_or(value)
        .starts_with(|first: char| first.is_ascii_digit())
}

#[derive(Default)]
struct Command {
    piped: bool,
    words: Vec<String>,
}

/// Split a shell script into its commands, or `None` when it has anything beyond quoted
/// words, paths with wildcards, hidden errors, pipes and lists.
fn split(script: &str) -> Option<Vec<Command>> {
    let mut commands = vec![Command::default()];
    let mut word: Option<String> = None;
    let mut rest = script;
    while let Some(next) = rest.chars().next() {
        if word.is_none() {
            let hidden = ["2>/dev/null", "2>&1"]
                .iter()
                .find_map(|redirect| rest.strip_prefix(redirect))
                .filter(|after| after.is_empty() || after.starts_with([' ', '\n', ';', '|', '&']));
            if let Some(after) = hidden {
                rest = after;
                continue;
            }
        }
        let operator = ["&&", "||", "|", ";", "\n"]
            .into_iter()
            .find(|operator| rest.starts_with(operator));
        if operator.is_some() || matches!(next, ' ' | '\t') {
            commands.last_mut()?.words.extend(word.take());
            if let Some(operator) = operator {
                commands.push(Command {
                    piped: operator == "|",
                    words: Vec::new(),
                });
            }
            rest = &rest[operator.map_or(1, str::len)..];
            continue;
        }
        let word = word.get_or_insert_with(String::new);
        rest = &rest[next.len_utf8()..];
        match next {
            '\'' | '"' => {
                let (quoted, after) = rest.split_once(next)?;
                if next == '"' && quoted.contains(['$', '`', '\\', '!']) {
                    return None;
                }
                word.push_str(quoted);
                rest = after;
            }
            // A name that a wildcard matches could look like an option, but not after `/`.
            '*' | '?' | '[' | ']' if word.starts_with('/') => word.push(next),
            _ if next.is_alphanumeric() || "-_./:=@%+,".contains(next) => word.push(next),
            _ => return None,
        }
    }
    commands.last_mut()?.words.extend(word);
    commands.retain(|command| !command.words.is_empty());
    Some(commands)
}
