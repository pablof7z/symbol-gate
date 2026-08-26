//! Parameter descriptions read from the callable that declares them.
//!
//! No mainstream language documents a parameter on the parameter. Rust writes
//! an `# Arguments` section in the callable's doc comment, TypeScript and
//! JavaScript write `@param` tags in its JSDoc. Extraction attaches
//! documentation to the symbol it was written on, so without this a parameter's
//! description stays on its parent and no parameter is ever described.
//!
//! This is not inheritance: a parameter never receives its callable's summary,
//! only the entry that names that parameter.

use std::collections::BTreeMap;

use crate::canonical::normalize_one_line;

/// A callable's documentation split into prose and per-parameter entries.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SplitDocumentation {
    /// The documentation with the parameter section removed.
    ///
    /// Removed so one sentence is not signed twice, on two symbols, where
    /// editing it would produce two review items for one edit.
    pub remainder: String,
    /// Descriptions by declared parameter name, in name order.
    pub parameters: BTreeMap<String, String>,
}

/// Split a callable's documentation into prose and parameter descriptions.
///
/// Recognizes the two conventional forms:
///
/// - a Rust `# Arguments` or `# Parameters` section, whose entries are written
///   ``* `name` - text``, ``- `name`: text``, or the same without backticks;
/// - JSDoc `@param name text` and `@param {Type} name text`, optionally with a
///   hyphen before the text.
///
/// An entry's text may wrap onto continuation lines. Anything that does not
/// parse is left in `remainder` rather than guessed at.
pub fn split(documentation: &str) -> SplitDocumentation {
    let mut parameters: BTreeMap<String, String> = BTreeMap::new();
    let mut remainder: Vec<String> = Vec::new();
    let mut pending: Option<(String, Vec<String>)> = None;
    let mut in_section = false;

    // A fenced example may contain lines that look like entries; code is never
    // documentation about a parameter.
    let mut in_fence = false;

    for line in documentation.lines() {
        let trimmed = line.trim();

        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            flush(&mut pending, &mut parameters);
            in_section = false;
            remainder.push(line.to_string());
            continue;
        }
        if in_fence {
            remainder.push(line.to_string());
            continue;
        }

        if let Some(heading) = heading_text(trimmed) {
            flush(&mut pending, &mut parameters);
            let lowered = heading.to_ascii_lowercase();
            // Generic and lifetime parameters are reviewable symbols too, and
            // a `# Type Parameters` section is the only place a language offers
            // to describe one. Entries are matched by name, so which section a
            // name appeared under does not matter.
            in_section = matches!(
                lowered.as_str(),
                "arguments"
                    | "parameters"
                    | "params"
                    | "args"
                    | "type parameters"
                    | "type params"
                    | "generics"
                    | "lifetimes"
            );
            if in_section {
                // The heading introduces the section this function consumes, so
                // it must not survive into the callable's own prose.
                continue;
            }
            remainder.push(line.to_string());
            continue;
        }

        if let Some((name, text)) = jsdoc_entry(trimmed) {
            flush(&mut pending, &mut parameters);
            pending = Some((name, vec![text]));
            continue;
        }

        if in_section {
            if let Some((name, text)) = section_entry(trimmed) {
                flush(&mut pending, &mut parameters);
                pending = Some((name, vec![text]));
                continue;
            }
        }

        // A continuation line belongs to the entry above it: indented or simply
        // non-empty prose directly following one.
        if pending.is_some() && !trimmed.is_empty() && !trimmed.starts_with('#') {
            if let Some((_, text)) = pending.as_mut() {
                text.push(trimmed.to_string());
            }
            continue;
        }

        flush(&mut pending, &mut parameters);
        if trimmed.is_empty() && in_section {
            // Blank lines inside the section are structure, not prose.
            continue;
        }
        if !in_section {
            remainder.push(line.to_string());
        }
    }
    flush(&mut pending, &mut parameters);

    SplitDocumentation {
        remainder: remainder.join("\n").trim().to_string(),
        parameters,
    }
}

/// Record a finished entry, dropping one whose text normalized away to nothing.
fn flush(pending: &mut Option<(String, Vec<String>)>, out: &mut BTreeMap<String, String>) {
    if let Some((name, text)) = pending.take() {
        let joined = normalize_one_line(&text.join(" "));
        if !joined.is_empty() {
            out.insert(name, joined);
        }
    }
}

/// The text of a Markdown ATX heading, if the line is one.
fn heading_text(line: &str) -> Option<&str> {
    let rest = line.strip_prefix('#')?;
    Some(rest.trim_start_matches('#').trim())
}

/// Parse a JSDoc `@param` tag into a parameter name and its description.
fn jsdoc_entry(line: &str) -> Option<(String, String)> {
    let rest = line
        .trim_start_matches('*')
        .trim()
        .strip_prefix("@param")
        .or_else(|| line.trim_start_matches('*').trim().strip_prefix("@arg"))?;
    let mut rest = rest.trim_start();
    // An optional `{Type}`: the declared type is already canonical shape on the
    // parameter, so repeating it in the description would sign it twice.
    if let Some(after) = rest.strip_prefix('{') {
        let mut depth = 1usize;
        let mut end = None;
        for (index, ch) in after.char_indices() {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(index);
                        break;
                    }
                }
                _ => {}
            }
        }
        rest = after[end? + 1..].trim_start();
    }
    let (name, text) = split_name(rest)?;
    Some((name, strip_separator(text)))
}

/// Parse a Rust `# Arguments` list entry into a name and its description.
fn section_entry(line: &str) -> Option<(String, String)> {
    let rest = line
        .strip_prefix("* ")
        .or_else(|| line.strip_prefix("- "))
        .or_else(|| line.strip_prefix("+ "))?
        .trim_start();
    let (name, text) = split_name(rest)?;
    Some((name, strip_separator(text)))
}

/// Take a leading parameter name, backtick-quoted or bare, and return the rest.
fn split_name(rest: &str) -> Option<(String, &str)> {
    if let Some(after) = rest.strip_prefix('`') {
        let end = after.find('`')?;
        let name = &after[..end];
        return valid_name(name).then(|| (name.to_string(), after[end + 1..].trim_start()));
    }
    let end = rest
        .char_indices()
        .find(|(index, c)| {
            !(c.is_alphanumeric() || *c == '_' || *c == '$' || (*index == 0 && *c == '\''))
        })
        .map_or(rest.len(), |(index, _)| index);
    let name = &rest[..end];
    valid_name(name).then(|| (name.to_string(), rest[end..].trim_start()))
}

/// Whether a token can be a declared parameter name in either language.
fn valid_name(name: &str) -> bool {
    // A lifetime is written `'a` and is a declared name like any other.
    let bare = name.strip_prefix('\'').unwrap_or(name);
    !bare.is_empty()
        && bare.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '$')
        && !bare.starts_with(|c: char| c.is_ascii_digit())
}

/// Drop the punctuation conventionally written between a name and its text.
fn strip_separator(text: &str) -> String {
    let trimmed = text.trim_start();
    for separator in ["--", "—", "-", ":", "–"] {
        if let Some(rest) = trimmed.strip_prefix(separator) {
            return rest.trim_start().to_string();
        }
    }
    trimmed.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(doc: &str) -> Vec<(String, String)> {
        split(doc).parameters.into_iter().collect()
    }

    #[test]
    fn a_rust_arguments_section_describes_each_parameter() {
        let doc = "Add a goal to one team.\n\n# Arguments\n\n\
                   * `team_name` - name of team that scored\n\
                   * `time_offset` - time when goal happened\n";
        assert_eq!(
            params(doc),
            vec![
                ("team_name".to_string(), "name of team that scored".to_string()),
                ("time_offset".to_string(), "time when goal happened".to_string()),
            ]
        );
    }

    #[test]
    fn the_callable_keeps_its_own_prose_without_the_section() {
        let doc = "Add a goal to one team.\n\n# Arguments\n\n* `team_name` - who scored\n";
        let split = split(doc);
        assert_eq!(split.remainder, "Add a goal to one team.");
        // Signed once: the description lives on the parameter, not on both.
        assert!(!split.remainder.contains("who scored"));
    }

    #[test]
    fn jsdoc_param_tags_describe_each_parameter() {
        let doc = "Add a goal.\n@param teamName - name of team that scored\n\
                   @param {number} timeOffset time when goal happened\n";
        assert_eq!(
            params(doc),
            vec![
                ("teamName".to_string(), "name of team that scored".to_string()),
                ("timeOffset".to_string(), "time when goal happened".to_string()),
            ]
        );
    }

    #[test]
    fn a_declared_type_never_becomes_part_of_the_description() {
        let doc = "@param {Array<RelayUrl>} relays where to send\n";
        assert_eq!(params(doc), vec![("relays".to_string(), "where to send".to_string())]);
    }

    #[test]
    fn every_conventional_separator_is_dropped() {
        for line in ["* `a` - text", "* `a`: text", "* `a` -- text", "* a — text", "- a: text"] {
            let doc = format!("# Arguments\n\n{line}\n");
            assert_eq!(params(&doc), vec![("a".to_string(), "text".to_string())], "{line}");
        }
    }

    #[test]
    fn a_wrapped_description_joins_onto_one_line() {
        let doc = "# Arguments\n\n* `budget` - how many events\n  the read may return\n";
        assert_eq!(
            params(doc),
            vec![("budget".to_string(), "how many events the read may return".to_string())]
        );
    }

    #[test]
    fn reflowing_a_description_does_not_change_it() {
        let wrapped = "# Arguments\n\n* `a` - one two\n  three four\n";
        let flat = "# Arguments\n\n* `a` - one two three four\n";
        assert_eq!(params(wrapped), params(flat));
    }

    #[test]
    fn a_fenced_example_is_never_read_as_a_parameter_entry() {
        let doc = "Docs.\n\n# Examples\n\n```\n* `not_a_param` - this is code\n```\n";
        assert!(split(doc).parameters.is_empty());
        assert!(split(doc).remainder.contains("not_a_param"));
    }

    #[test]
    fn a_section_ends_at_the_next_heading() {
        let doc = "# Arguments\n\n* `a` - text\n\n# Errors\n\nSomething else.\n";
        assert_eq!(params(doc), vec![("a".to_string(), "text".to_string())]);
        assert!(split(doc).remainder.contains("Something else."));
    }

    #[test]
    fn an_entry_with_no_text_is_not_a_description() {
        assert!(params("# Arguments\n\n* `a`\n").is_empty());
    }

    #[test]
    fn ordinary_prose_is_never_mistaken_for_an_entry() {
        let doc = "Takes a relay and a budget.\n\n- see the guide for details\n";
        assert!(params(doc).is_empty());
    }

    #[test]
    fn documentation_without_a_section_is_returned_unchanged() {
        let doc = "Just a summary.\n\nAnd more prose.";
        let split = split(doc);
        assert!(split.parameters.is_empty());
        assert_eq!(split.remainder, doc);
    }

    #[test]
    fn output_is_deterministic_regardless_of_entry_order() {
        let a = "# Arguments\n\n* `x` - first\n* `y` - second\n";
        let b = "# Arguments\n\n* `y` - second\n* `x` - first\n";
        assert_eq!(params(a), params(b));
    }
}
