//! Superseded document and protocol versions (spec 031, 3.6.2): the
//! declarations the specs carry, and what a release may do with a version
//! that is, or is not, declared superseded.
//!
//! Everything here is a pure function of texts, dates and file names; the
//! `changelog` command reads them from the repository and its release tags.

use std::collections::BTreeSet;

use crate::audit::is_date;

/// One declaration line: `version` is superseded by `successor` and stays
/// readable up to and including `end` (`YYYY-MM-DD`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Declaration {
    pub version: String,
    pub successor: String,
    pub end: String,
}

/// A release, or the candidate, as far as 3.6.2 reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: (u64, u64, u64),
    /// Its date in UTC, `YYYY-MM-DD`.
    pub date: String,
    pub declared: Vec<Declaration>,
}

/// `X.Y.Z`, with a candidate's `-rc.N` left off.
pub fn family_version(v: &str) -> Option<(u64, u64, u64)> {
    let mut parts = v.split("-rc.").next()?.split('.');
    let mut next = || {
        let p = parts.next()?;
        let canonical = !p.is_empty()
            && p.bytes().all(|b| b.is_ascii_digit())
            && (p == "0" || !p.starts_with('0'));
        canonical.then(|| p.parse().ok()).flatten()
    };
    let out = (next()?, next()?, next()?);
    parts.next().is_none().then_some(out)
}

/// Whether a spec's front matter says `status: approved`: a draft's lines
/// are proposals and declare nothing.
pub fn is_approved(spec: &str) -> bool {
    let mut lines = spec.lines();
    lines.next() == Some("---")
        && lines.take_while(|l| *l != "---").any(|l| {
            l.strip_prefix("status:")
                .is_some_and(|v| v.trim().trim_matches(['"', '\'']) == "approved")
        })
}

/// The declarations of one spec's requirement text. A fenced block is an
/// example and the implementation record is history: neither declares. A line
/// that starts like a declaration and has another form is an error, never
/// skipped.
pub fn declarations(spec: &str) -> Result<Vec<Declaration>, String> {
    let mut out = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    let mut record: Option<usize> = None;
    for (n, line) in spec.lines().enumerate() {
        let text = line.trim();
        let mark = text.chars().next().filter(|c| matches!(c, '`' | '~'));
        let run = mark.map_or(0, |m| text.chars().take_while(|c| *c == m).count());
        if let Some((m, len)) = fence {
            if mark == Some(m) && run >= len && text.chars().count() == run {
                fence = None;
            }
            continue;
        }
        if let (Some(m), true) = (mark, run >= 3) {
            fence = Some((m, run));
            continue;
        }
        let level = line.chars().take_while(|c| *c == '#').count();
        if level > 0 && line[level..].starts_with(' ') {
            if record.is_none_or(|r| level <= r) {
                let title = line[level..]
                    .trim_start_matches(|c: char| c == ' ' || c == '.' || c.is_ascii_digit());
                record = title
                    .trim_end()
                    .eq_ignore_ascii_case("implementation record")
                    .then_some(level);
            }
            continue;
        }
        if record.is_some() || !looks_declared(text) {
            continue;
        }
        out.push(parse(text).ok_or_else(|| {
            format!(
                "line {}: not a declaration of the form \"Superseded: `<name>/<n>` by \
                 `<name>/<m>`, readable until YYYY-MM-DD.\": {text}",
                n + 1
            )
        })?);
    }
    Ok(out)
}

/// `superseded:` after any list, quote or emphasis marks.
fn looks_declared(text: &str) -> bool {
    let t = text
        .trim_start_matches(|c: char| {
            c.is_ascii_digit() || matches!(c, ' ' | '-' | '*' | '+' | '>' | '_' | '.' | ')' | '`')
        })
        .to_ascii_lowercase();
    t.strip_prefix("superseded")
        .is_some_and(|r| r.trim_start_matches(['*', '_', '`', ' ']).starts_with(':'))
}

fn parse(text: &str) -> Option<Declaration> {
    let rest = text.strip_prefix("Superseded: `")?;
    let (version, rest) = rest.split_once("` by `")?;
    let (successor, rest) = rest.split_once("`, readable until ")?;
    let end = rest.strip_suffix('.')?;
    let known = is_version_name(version) && is_version_name(successor) && version != successor;
    (known && is_date(end)).then(|| Declaration {
        version: version.into(),
        successor: successor.into(),
        end: end.into(),
    })
}

/// A versioned name: `rustev.<name>/<n>` with a canonical number.
fn is_version_name(v: &str) -> bool {
    v.split_once('/').is_some_and(|(name, n)| {
        name.strip_prefix("rustev.").is_some_and(|r| {
            !r.is_empty()
                && r.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-.".contains(&b))
        }) && !n.starts_with('0')
            && !n.is_empty()
            && n.bytes().all(|b| b.is_ascii_digit())
    })
}

/// The document version a published schema file describes:
/// `rustev.definition-2.template.schema.json` is `rustev.definition/2`.
pub fn schema_version(file: &str) -> Option<String> {
    let (name, rest) = file.strip_suffix(".schema.json")?.rsplit_once('-')?;
    let n = rest.split('.').next()?;
    let version = format!("{name}/{n}");
    is_version_name(&version).then_some(version)
}

/// The date twelve months after `date`. From a 29 February it is the 29th of
/// the next February, which no year has: it still orders after the 28th and
/// before 1 March, so 1 March is the first date that satisfies it.
fn twelve_months_after(date: &str) -> String {
    let (year, rest) = date.split_at(4);
    format!("{:04}{rest}", year.parse::<u32>().unwrap_or(0) + 1)
}

/// The superseded versions the notes of `now` list, with their end dates, or
/// every way `now` breaks 3.6.2.
///
/// `earlier` holds every release before `now`, oldest first. `before` and
/// `after` are the document versions with a published schema at the previous
/// release and now.
pub fn check(
    earlier: &[Release],
    now: &Release,
    before: &BTreeSet<String>,
    after: &BTreeSet<String>,
) -> Result<Vec<(String, String)>, Vec<String>> {
    let mut errors = Vec::new();
    let mut current: Vec<&Declaration> = now.declared.iter().collect();
    current.sort();
    for pair in current.windows(2) {
        if pair[0].version == pair[1].version {
            errors.push(format!(
                "`{}` is declared superseded twice",
                pair[0].version
            ));
        }
    }

    let of = |r: &Release, v: &str| r.declared.iter().find(|d| d.version == v).cloned();
    // The first release that carries a declaration of `v`, the end date the
    // newest one states, and whether the window has ended by `now`.
    let window = |v: &str| {
        let first = earlier.iter().find(|r| of(r, v).is_some())?;
        let end = earlier.iter().rev().find_map(|r| of(r, v))?.end;
        let minor = |r: &Release| (r.version.0, r.version.1);
        let since: BTreeSet<_> = earlier
            .iter()
            .map(minor)
            .filter(|m| *m > minor(first))
            .collect();
        let ended = now.date > end && since.len() >= 2;
        Some((first, end, ended))
    };

    for d in &current {
        let start = match window(&d.version) {
            None => {
                if after.contains(&d.version) && !after.contains(&d.successor) {
                    errors.push(format!(
                        "`{}` is declared superseded by `{}`, which has no published schema",
                        d.version, d.successor
                    ));
                }
                &now.date
            }
            Some((first, end, _)) => {
                if d.end < end && now.date <= end {
                    errors.push(format!(
                        "the end date of `{}` moves from {end}, which a release stated, to the \
                         earlier {}",
                        d.version, d.end
                    ));
                }
                &first.date
            }
        };
        let least = twelve_months_after(start);
        if d.end < least {
            errors.push(format!(
                "`{}` is readable until {}, less than twelve months after {start}, the date of \
                 the first release that declares it superseded",
                d.version, d.end
            ));
        }
    }

    let published: BTreeSet<&str> = earlier
        .iter()
        .flat_map(|r| r.declared.iter().map(|d| d.version.as_str()))
        .collect();
    for v in published {
        if current.iter().any(|d| d.version == v) {
            continue;
        }
        if let Some((_, end, false)) = window(v) {
            errors.push(format!(
                "the declaration of `{v}` is gone before its window ends (readable until {end} \
                 and for two later minor releases)"
            ));
        }
    }
    for v in before.difference(after) {
        // The later of the end dates that earlier releases stated and that
        // this one declares: its notes would call the version readable.
        let held = current
            .iter()
            .find(|d| d.version == *v && d.end >= now.date)
            .map(|d| d.end.clone());
        let window = window(v).map(|(first, end, ended)| match held {
            Some(later) if later > end => (first, later, false),
            _ => (first, end, ended),
        });
        match window {
            Some((_, _, true)) => {}
            Some((_, end, false)) => errors.push(format!(
                "`{v}` is dropped before its window ends (readable until {end} and for two \
                 later minor releases)"
            )),
            None => errors.push(format!(
                "`{v}` is dropped and no earlier release declares it superseded"
            )),
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    Ok(current
        .iter()
        .filter(|d| d.end >= now.date)
        .map(|d| (d.version.clone(), d.end.clone()))
        .collect())
}
