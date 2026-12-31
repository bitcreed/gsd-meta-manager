//! Redaction happens before bytes reach a file, never in `src/ui/`, with no raw sidecar, unredact
//! path or bypass: new writers of child output must call it.
//! One alternation, one pass, order significant (leftmost-first); separate passes let one rule
//! consume another's output. Rules go only in [`PARTS`].
//! Not a guarantee: a secret with no recognisable shape gets through. Log only redacted text from
//! here.

use std::sync::LazyLock;

use regex::{Captures, Regex};
use serde_json::{Map, Value};

/// Which consumers read a rule in [`PARTS`]: one table, so no second copy can drift.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretClass {
    /// Read by both [`redact`] and the pre-push scanner; a match blocks a push.
    Credential,
    /// A privacy shape (home, scratch path): [`redact`] only, never blocks.
    PathHygiene,
}

/// `(group name, pattern, replacement literal, class)`, **in significant order**. No pattern may
/// match a replacement.
const PARTS: &[(&str, &str, &str, SecretClass)] = &[
    // `BLOCK` is the armor of an exported PGP secret key. The END part is required:
    // without it, a file that only quotes a BEGIN line would block a push.
    (
        "pem",
        r"-----BEGIN [A-Z ]*PRIVATE KEY(?: BLOCK)?-----(?s:.)*?-----END [A-Z ]*PRIVATE KEY(?: BLOCK)?-----",
        "[REDACTED:private-key]",
        SecretClass::Credential,
    ),
    // Scan to end of line, not whitespace: otherwise `authorization: Basic <base64>` redacts only
    // `Basic` and writes the credential to disk.
    (
        "authz",
        r#"(?i:authorization)[ \t]*[:=][ \t]*"?[^\r\n"]{4,}"#,
        "[REDACTED:authorization]",
        SecretClass::Credential,
    ),
    (
        "env",
        r#"(?i:[A-Za-z_][A-Za-z0-9_]*(?:TOKEN|SECRET|PASSWORD|PASSWD|API_?KEY|_KEY|CREDENTIALS?))[ \t]*[:=][ \t]*"?[^\s"',}\]]+"#,
        "[REDACTED:env]",
        SecretClass::Credential,
    ),
    (
        "bearer",
        r"(?i:bearer)[ \t]+[A-Za-z0-9._\-+/=]{8,}",
        "[REDACTED:bearer]",
        SecretClass::Credential,
    ),
    (
        "skant",
        r"sk-ant-[A-Za-z0-9_\-]{8,}",
        "[REDACTED:anthropic-key]",
        SecretClass::Credential,
    ),
    (
        "sk",
        r"\bsk-[A-Za-z0-9_\-]{16,}",
        "[REDACTED:api-key]",
        SecretClass::Credential,
    ),
    (
        "ghpat",
        r"\bgithub_pat_[A-Za-z0-9_]{20,}",
        "[REDACTED:github-token]",
        SecretClass::Credential,
    ),
    (
        "gh",
        r"\bgh[pousr]_[A-Za-z0-9]{20,}",
        "[REDACTED:github-token]",
        SecretClass::Credential,
    ),
    (
        "aws",
        r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b",
        "[REDACTED:aws-key-id]",
        SecretClass::Credential,
    ),
    (
        "slack",
        r"\bxox[baprs]-[A-Za-z0-9\-]{10,}",
        "[REDACTED:slack-token]",
        SecretClass::Credential,
    ),
    (
        "jwt",
        r"\beyJ[A-Za-z0-9_\-]{6,}\.[A-Za-z0-9_\-]{6,}\.[A-Za-z0-9_\-]{6,}",
        "[REDACTED:jwt]",
        SecretClass::Credential,
    ),
    (
        "uinfo",
        r#"(?:[A-Za-z][A-Za-z0-9+.\-]*)://[^/\s:@"]+:[^/\s@"]+@"#,
        "[REDACTED:userinfo]@",
        SecretClass::Credential,
    ),
    // Dash-encoded forms (`-home-<user>-<repo>`, Claude Code's session directories) must come
    // before the slash forms.
    (
        "dtmp",
        r"-tmp-claude-[^/\s\\\x22]*",
        "-tmp-scratch-",
        SecretClass::PathHygiene,
    ),
    (
        "dhome",
        r"-(?:home|Users|root)-[^/\s\\\x22]*",
        "-home-redacted-project",
        SecretClass::PathHygiene,
    ),
    // `[` and `]` are excluded from the tail class, or `/home/[REDACTED:user]` re-matches and gains
    // a bracket per pass.
    (
        "stmp",
        r"/tmp/claude-[0-9]+",
        "/tmp/claude-[REDACTED:uid]",
        SecretClass::PathHygiene,
    ),
    (
        "shome",
        r#"/(?:home|Users|var/home)/[^/\s"':,)\[\]}\\]+"#,
        "/home/[REDACTED:user]",
        SecretClass::PathHygiene,
    ),
];

static RE: LazyLock<Regex> = LazyLock::new(|| build_alternation(|_| true));

/// One builder, so every consumer's alternation names the fired rule by capture group.
fn build_alternation(keep: impl Fn(SecretClass) -> bool) -> Regex {
    let alt = PARTS
        .iter()
        .filter(|(_, _, _, class)| keep(*class))
        .map(|(name, pattern, _, _)| format!("(?P<{name}>{pattern})"))
        .collect::<Vec<_>>()
        .join("|");
    Regex::new(&alt).expect("redaction alternation must compile")
}

/// The scanner's view, narrower than [`redact`]'s: a match blocks a push.
pub fn credential_alternation() -> &'static Regex {
    static CREDENTIAL_RE: LazyLock<Regex> =
        LazyLock::new(|| build_alternation(|class| class == SecretClass::Credential));
    &CREDENTIAL_RE
}

/// Lets the scanner name the rule without holding its own copy of the patterns.
pub fn credential_rule_names() -> &'static [&'static str] {
    static NAMES: LazyLock<Vec<&'static str>> = LazyLock::new(|| {
        PARTS
            .iter()
            .filter(|(_, _, _, class)| *class == SecretClass::Credential)
            .map(|(name, _, _, _)| *name)
            .collect()
    });
    &NAMES
}

/// This process's actual home in both encodings, for unusual roots (`/opt/me`) the generic shapes
/// miss. Same replacements as the generic rules, so both layers reach one fixed point.
static HOST_RE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    let home = dirs::home_dir()?.to_str()?.to_owned();
    // A home of `/` or an empty home would match everything; refuse it.
    if home.len() < 2 {
        return None;
    }
    let dashed = home.replace('/', "-");
    let alt = format!(
        "(?P<hdash>{})|(?P<hslash>{})",
        regex::escape(&dashed),
        regex::escape(&home)
    );
    Regex::new(&alt).ok()
});

/// Generic rules first: a bare `/home/<user>` is a substring of `/var/home/<user>`, so the host
/// layer running first would strip the context the generic rule needs.
pub fn redact(s: &str) -> String {
    let generic = RE.replace_all(s, |caps: &Captures| {
        for (name, _, replacement, _) in PARTS {
            if caps.name(name).is_some() {
                return (*replacement).to_string();
            }
        }
        unreachable!("a match with no named group")
    });

    match HOST_RE.as_ref() {
        None => generic.into_owned(),
        Some(host) => host
            .replace_all(&generic, |caps: &Captures| {
                if caps.name("hdash").is_some() {
                    "-home-redacted-project"
                } else {
                    "/home/[REDACTED:user]"
                }
                .to_string()
            })
            .into_owned(),
    }
}

/// Rewrites every string leaf and object key (paths appear in keys). Walking the tree, unlike
/// rewriting the serialised line, cannot produce invalid JSON.
pub fn redact_value(v: &mut Value) {
    match v {
        Value::String(s) => {
            let redacted = redact(s);
            if redacted != *s {
                *s = redacted;
            }
        }
        Value::Array(a) => a.iter_mut().for_each(redact_value),
        Value::Object(m) => {
            // `Map` has no rename-key API; `mem::take` avoids cloning values.
            let mut out = Map::with_capacity(m.len());
            for (k, mut val) in std::mem::take(m) {
                redact_value(&mut val);
                let new_key = redact(&k);
                match out.entry(new_key.clone()) {
                    serde_json::map::Entry::Vacant(e) => {
                        e.insert(val);
                    }
                    // Keys can collapse to one redacted literal: disambiguate, never overwrite.
                    serde_json::map::Entry::Occupied(_) => {
                        let mut i = 2usize;
                        loop {
                            let candidate = format!("{new_key}#{i}");
                            if !out.contains_key(&candidate) {
                                out.insert(candidate, val);
                                break;
                            }
                            i += 1;
                        }
                    }
                }
            }
            *m = out;
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `(name, input, expected)` with exact outputs: "output changed" would pass a prose mangler.
    /// The unchanged rows pin that prose survives.
    const CORPUS: &[(&str, &str, &str)] = &[
        (
            "slash home",
            "cwd is /home/blk/projects/rust/gsd-meta-manager/src",
            "cwd is /home/[REDACTED:user]/projects/rust/gsd-meta-manager/src",
        ),
        (
            "macos home",
            "cwd is /Users/andy/Code/thing",
            "cwd is /home/[REDACTED:user]/Code/thing",
        ),
        (
            "silverblue home",
            "cwd is /var/home/blk/projects/x",
            "cwd is /home/[REDACTED:user]/projects/x",
        ),
        (
            "slash tmp scratch",
            "scratch /tmp/claude-1000/work",
            "scratch /tmp/claude-[REDACTED:uid]/work",
        ),
        (
            "dash home nested in a slash path",
            "/home/blk/.claude/projects/-home-blk-projects-rust-gsd-meta-manager/x.jsonl",
            "/home/[REDACTED:user]/.claude/projects/-home-redacted-project/x.jsonl",
        ),
        (
            "dash home under a slash tmp path",
            "/tmp/x/-home-blk-projects-y/z",
            "/tmp/x/-home-redacted-project/z",
        ),
        (
            "dash users home",
            "sess dir -Users-andy-Code-thing here",
            "sess dir -home-redacted-project here",
        ),
        (
            "dash tmp scratch directory",
            "/tmp/claude-1000/-home-blk-projects-rust-gsd-meta-manager/4661fdcd/scratchpad",
            "/tmp/claude-[REDACTED:uid]/-home-redacted-project/4661fdcd/scratchpad",
        ),
        (
            "dash tmp claude session prefix",
            "sess -tmp-claude-1000--home-blk-projects-x/memory/",
            "sess -tmp-scratch-/memory/",
        ),
        (
            "anthropic key",
            "key sk-ant-api03-AbCdEf012345_-XyZ end",
            "key [REDACTED:anthropic-key] end",
        ),
        (
            "generic provider key",
            "OPENAI sk-proj-abcdefghijklmnopqrstuvwxyz012345 end",
            "OPENAI [REDACTED:api-key] end",
        ),
        (
            "github classic token",
            "token ghp_ABCDEFGHIJKLMNOPQRSTUVWXYZ012345 end",
            "token [REDACTED:github-token] end",
        ),
        (
            "github fine-grained token",
            "github_pat_11ABCDEFG0abcdefghijklmnop_qrstuvwxyz01234",
            "[REDACTED:github-token]",
        ),
        (
            "aws access key id",
            "AWS AKIAIOSFODNN7EXAMPLE here",
            "AWS [REDACTED:aws-key-id] here",
        ),
        (
            "slack token",
            "xoxb-1234567890-abcdefghijkl",
            "[REDACTED:slack-token]",
        ),
        (
            "jwt",
            "tok eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U end",
            "tok [REDACTED:jwt] end",
        ),
        (
            "url userinfo",
            "clone https://andy:hunter2@github.com/org/repo.git",
            "clone [REDACTED:userinfo]@github.com/org/repo.git",
        ),
        (
            "pem private key block",
            "-----BEGIN RSA PRIVATE KEY-----\nMIIBOgIBAAJBAKj34GkxFhD9\nabcdefgh\n-----END RSA PRIVATE KEY-----",
            "[REDACTED:private-key]",
        ),
        // Split, so that this file does not hold the shape the scan blocks.
        (
            "pgp private key block",
            concat!(
                "key: -----BEGIN PGP PRIVATE",
                " KEY BLOCK-----\n\nlQOYBGFrZWZha2VmYWtl\n=AbCd\n-----END PGP PRIVATE",
                " KEY BLOCK----- end"
            ),
            "key: [REDACTED:private-key] end",
        ),
        // `authz basic`: stopping at whitespace would redact only the scheme word and leave the
        // base64 credential.
        (
            "authorization bearer header",
            "Authorization: Bearer abc123def456ghi789",
            "[REDACTED:authorization]",
        ),
        (
            "authorization basic header with base64",
            "authorization: Basic dXNlcjpwYXNzd29yZA==",
            "[REDACTED:authorization]",
        ),
        (
            "bare bearer scheme",
            "hdr was Bearer abc123def456ghi789 ok",
            "hdr was [REDACTED:bearer] ok",
        ),
        (
            "env token",
            "GITHUB_TOKEN=ghp_zzzzzzzzzzzzzzzzzzzzzzzzzz",
            "[REDACTED:env]",
        ),
        (
            "env secret",
            "MY_SECRET=supersecretvalue rest",
            "[REDACTED:env] rest",
        ),
        (
            "env anthropic key",
            "ANTHROPIC_API_KEY=sk-ant-xxxxxxxxxxxxxxxx",
            "[REDACTED:env]",
        ),
        (
            "env password",
            "DB_PASSWORD: hunter2 and more",
            "[REDACTED:env] and more",
        ),
        (
            "path in a json leaf",
            r#"{"memory_paths":{"/home/blk/.claude/CLAUDE.md":1}}"#,
            r#"{"memory_paths":{"/home/[REDACTED:user]/.claude/CLAUDE.md":1}}"#,
        ),
        (
            "prose naming a planning path",
            "The phase writes .planning/meta-manager/runs/ and is fine.",
            "The phase writes .planning/meta-manager/runs/ and is fine.",
        ),
        (
            "url with a port but no userinfo",
            "see https://example.com:8443/path/to/x",
            "see https://example.com:8443/path/to/x",
        ),
        (
            "env var name with no assignment",
            "the API_KEY variable is documented",
            "the API_KEY variable is documented",
        ),
    ];

    #[test]
    fn every_corpus_case_redacts_exactly_as_specified() {
        assert!(
            CORPUS.len() >= 27,
            "the corpus is a floor, not a sample: {} rows",
            CORPUS.len()
        );

        for (name, input, expected) in CORPUS {
            assert_eq!(&redact(input), expected, "corpus row `{name}`");
        }

        // The base64 must be gone, not merely the scheme word.
        let (_, basic_input, basic_expected) = CORPUS
            .iter()
            .find(|(name, _, _)| *name == "authorization basic header with base64")
            .expect("the header row must stay in the corpus");
        assert!(basic_input.contains("dXNlcjpwYXNzd29yZA=="));
        assert!(
            !basic_expected.contains("dXNlcjpwYXNzd29yZA=="),
            "the credential after the scheme word must not survive"
        );

        // Counted so a later edit cannot quietly turn the redactor into a prose shredder.
        let unchanged = CORPUS
            .iter()
            .filter(|(_, input, expected)| input == expected)
            .count();
        assert!(
            unchanged >= 3,
            "at least three rows must expect their input back verbatim, found {unchanged}"
        );
    }

    #[test]
    fn redaction_is_idempotent_over_the_whole_corpus() {
        // Detects a replacement that is itself redactable, or one rule eating another's output.
        for (name, input, _) in CORPUS {
            let once = redact(input);
            let twice = redact(&once);
            assert_eq!(once, twice, "corpus row `{name}` is not a fixed point");
        }
    }

    #[test]
    fn object_keys_are_redacted_and_collisions_are_disambiguated() {
        let mut value = serde_json::json!({
            "text": "run with GITHUB_TOKEN=ghp_zzzzzzzzzzzzzzzzzzzzzzzzzz in /home/blk/p",
            "memory_paths": {
                "/home/blk/.claude/CLAUDE.md": 1,
                "/home/andy/.claude/CLAUDE.md": 2
            },
            "nested": [ { "cwd": "/home/blk/x" }, [ "/home/blk/y" ] ],
            "cost": 1.83,
            "ok": true,
            "nil": null
        });
        redact_value(&mut value);

        let base = "/home/[REDACTED:user]/.claude/CLAUDE.md";
        let paths = value["memory_paths"]
            .as_object()
            .expect("memory_paths stays an object");
        assert!(paths.contains_key(base), "keys must be redacted too (D-23)");
        assert!(
            paths.contains_key(&format!("{base}#2")),
            "two distinct keys collapsing to one literal must be disambiguated, \
             never silently overwritten: {paths:?}"
        );
        assert_eq!(paths.len(), 2, "no field may be lost to a key collision");

        // Non-string scalars are untouched, so the walk cannot corrupt a payload.
        assert_eq!(value["cost"], serde_json::json!(1.83));
        assert_eq!(value["ok"], serde_json::json!(true));
        assert_eq!(value["nil"], serde_json::Value::Null);

        assert_eq!(value["nested"][0]["cwd"], "/home/[REDACTED:user]/x");
        assert_eq!(value["nested"][1][0], "/home/[REDACTED:user]/y");
        assert_eq!(
            value["text"],
            "run with [REDACTED:env] in /home/[REDACTED:user]/p"
        );

        let rendered = serde_json::to_string(&value).expect("serialises");
        serde_json::from_str::<Value>(&rendered).expect("and reparses as valid JSON");
    }

    #[test]
    fn a_payload_with_embedded_newlines_still_serialises_to_one_line() {
        let mut value = serde_json::json!({
            "kind": "exec_event",
            "text": "line one\nline two\r\n{\"kind\":\"forged\",\"seq\":99}\n",
        });
        redact_value(&mut value);
        let line = serde_json::to_string(&value).expect("serialises");

        assert!(
            !line.contains('\n'),
            "a raw newline in the line would forge a second NDJSON record"
        );
        assert!(!line.contains('\r'));
        assert!(
            line.contains("\\n"),
            "the newline must survive as an escape inside the string"
        );
        serde_json::from_str::<Value>(&line).expect("still valid JSON");
    }

    #[test]
    fn the_runtime_home_prefix_is_redacted_in_both_encodings() {
        // Independent of the real home: both encodings must map to the generic literals and be a
        // fixed point.
        let Some(home) = dirs::home_dir().and_then(|p| p.to_str().map(str::to_owned)) else {
            // No discoverable home: the host layer is inert, so passing is correct.
            return;
        };
        if home.len() < 2 {
            return;
        }

        let slash = format!("cwd is {home}/projects/thing");
        let out = redact(&slash);
        assert!(!out.contains(&home), "the runtime home survived: {out}");
        assert!(
            out.contains("/home/[REDACTED:user]"),
            "the slash form must map to the generic literal: {out}"
        );
        assert_eq!(redact(&out), out, "and be a fixed point");

        let dashed_home = home.replace('/', "-");
        let dashed = format!("sess {dashed_home}-projects-thing here");
        let out = redact(&dashed);
        assert!(
            !out.contains(&dashed_home),
            "the dash-encoded runtime home survived: {out}"
        );
        assert!(
            out.contains("-home-redacted-project"),
            "the dash form must map to the generic literal: {out}"
        );
        assert_eq!(redact(&out), out, "and be a fixed point");
    }

    /// `(rule name, string containing that shape)`: a wrong rule name sends a human to the wrong
    /// line.
    const CREDENTIAL_SHAPES: &[(&str, &str)] = &[
        (
            "pem",
            "-----BEGIN RSA PRIVATE KEY-----\nMIIBOgIBAAJBAKj34\n-----END RSA PRIVATE KEY-----",
        ),
        ("authz", "authorization: Basic dXNlcjpwYXNzd29yZA=="),
        ("env", "GITHUB_TOKEN=ghp_zzzzzzzzzzzzzzzzzzzzzzzzzz"),
        ("bearer", "hdr was Bearer abc123def456ghi789 ok"),
        ("skant", "key sk-ant-api03-AbCdEf012345_-XyZ end"),
        ("sk", "OPENAI sk-proj-abcdefghijklmnopqrstuvwxyz012345 end"),
        (
            "ghpat",
            "github_pat_11ABCDEFG0abcdefghijklmnop_qrstuvwxyz01234",
        ),
        ("gh", "token ghp_ABCDEFGHIJKLMNOPQRSTUVWXYZ012345 end"),
        ("aws", "AWS AKIAIOSFODNN7EXAMPLE here"),
        ("slack", "xoxb-1234567890-abcdefghijkl"),
        (
            "jwt",
            "tok eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U end",
        ),
        ("uinfo", "clone https://andy:hunter2@github.com/org/repo.git"),
    ];

    fn credential_rule_for(input: &str) -> Option<&'static str> {
        let caps = credential_alternation().captures(input)?;
        credential_rule_names()
            .iter()
            .find(|name| caps.name(name).is_some())
            .copied()
    }

    #[test]
    fn the_credential_alternation_matches_every_credential_shape() {
        for (rule, input) in CREDENTIAL_SHAPES {
            assert_eq!(
                credential_rule_for(input),
                Some(*rule),
                "the credential alternation must match {rule} in {input:?}"
            );
        }

        // A floor, not a sample: a rule dropped from `Credential` stops blocking a push with no
        // other symptom.
        assert_eq!(
            credential_rule_names().len(),
            CREDENTIAL_SHAPES.len(),
            "every Credential-tagged rule needs a shape row here, and vice versa: {:?}",
            credential_rule_names()
        );
    }

    #[test]
    fn the_credential_alternation_ignores_a_home_directory_path_in_both_spellings() {
        // A home-directory string is not a secret; blocking on it would get the scanner switched
        // off.
        for benign in [
            "/home/andy/projects/x",
            "-home-andy-projects-x",
            "cwd is /Users/andy/Code/thing",
            "sess -tmp-claude-1000--home-andy-projects-x/memory/",
            "scratch /tmp/claude-1000/work",
        ] {
            assert_eq!(
                credential_rule_for(benign),
                None,
                "the credential alternation must not fire on the path-hygiene \
                 string {benign:?} — that is the redactor's job, not the scanner's"
            );
        }
    }

    #[test]
    fn both_classes_still_reach_redact_so_the_corpus_output_is_unchanged() {
        // The class split must not narrow redaction.
        assert_eq!(
            redact("cwd is /home/blk/projects/x"),
            "cwd is /home/[REDACTED:user]/projects/x",
            "a PathHygiene rule must still redact"
        );
        assert_eq!(
            redact("key sk-ant-api03-AbCdEf012345_-XyZ end"),
            "key [REDACTED:anthropic-key] end",
            "a Credential rule must still redact"
        );
        assert!(
            PARTS.len() > credential_rule_names().len(),
            "redact consumes strictly more rules than the scanner does, or the \
             two consumers are the same consumer"
        );
    }

    #[test]
    fn a_key_in_a_payload_is_gone_once_it_is_serialised() {
        let mut value = serde_json::json!({
            "text": "key sk-ant-api03-AbCdEf012345_-XyZ end",
        });
        redact_value(&mut value);
        let line = serde_json::to_string(&value).expect("serialises");
        assert!(!line.contains("sk-ant-api03"));
        assert!(line.contains("[REDACTED:anthropic-key]"));
        assert!(
            serde_json::from_str::<Value>(&line).is_ok(),
            "every produced line must reparse as JSON"
        );
    }
}
