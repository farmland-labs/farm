//! SPDX-License-Identifier: MIT OR Apache-2.0

//! `farm plan --format structure`: the names a Farmfile declares, for
//! machine consumption by tools that schedule goals.
//!
//! The output carries names only (goals, variants, targets with their host
//! patterns, each goal's `requires_host:` patterns and the effects it runs)
//! plus a hash of the Farmfile. Everything else stays out: other
//! operations, dependencies, task counts, `help:` texts, commands, probe
//! commands, environment and the text of skipped content. Free text from
//! the Farmfile could otherwise leave the machine that parsed it.
//!
//! Effects are named because a scheduler needs them to place goals that
//! change the outside world and to spot goals that share one (farm ADR
//! 0002 §8). Only effects some goal runs are listed.
//!
//! Profile names are listed so a scheduler can offer and check them (farm
//! ADR 0003 §7). Their branch patterns, `env:` values and secret names
//! stay out: where a project deploys and which secrets it uses is not the
//! scheduler's business.
//!
//! The structure does not depend on the machine that produces it: host
//! lists and `requires_host:` are reported, never evaluated here.
//!
//! The input is untrusted: its size is checked before it is read, and the
//! output is bounded (name grammar, name length, number of names). `plan`
//! only parses; it never runs `work:` or anything else from the Farmfile.

use std::collections::{BTreeSet, HashSet};
use std::fmt;
use std::io::Read;
use std::path::Path;

use farm::parser::{ParsedOperation as Operation, ParsedPlan};
use farm::vendor::protocol::platform::{HostPattern, Platform};
use serde::Serialize;
use sha2::{Digest, Sha256};

/// Version of the output format. Bump it whenever the output for the same
/// Farmfile can change (new fields, different parsing), so consumers that
/// cache structures by Farmfile hash know to parse again.
pub(crate) const SCHEMA: u32 = 5;

/// Largest Farmfile accepted for structure output.
pub(crate) const MAX_FARMFILE_BYTES: u64 = 256 * 1024;

/// Most goals, variants or targets in one structure (and host patterns per
/// target or goal).
pub(crate) const MAX_NAMES: usize = 1024;

/// Longest goal or variant name.
pub(crate) const MAX_NAME_LEN: usize = 128;

/// The structure of one Farmfile.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub(crate) struct Structure {
    pub schema: u32,
    /// `sha256:<hex>` of the Farmfile bytes.
    pub farmfile_hash: String,
    /// Sorted, without duplicates.
    pub variants: Vec<String>,
    /// Sorted by name. Empty without a `[target]` section: the project then
    /// builds natively on any host.
    pub targets: Vec<Target>,
    /// Sorted by name.
    pub goals: Vec<Goal>,
    /// Effects some goal runs, sorted by name.
    pub effects: Vec<Effect>,
    /// `[profile.<name>]` names, sorted.
    pub profiles: Vec<String>,
    /// Number of parts this farm did not recognise and skipped (their
    /// text is reported on stderr only). Non-zero means the structure may
    /// be incomplete, e.g. a Farmfile written for a newer farm.
    pub unrecognised: usize,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub(crate) struct Target {
    /// Canonical platform name
    pub name: String,
    /// Host patterns besides the native host, sorted
    pub hosts: Vec<String>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub(crate) struct Goal {
    pub name: String,
    /// `requires_host:` patterns of every operation the goal runs (with its
    /// dependencies), sorted. A host must match all of them.
    pub requires_host: Vec<String>,
    /// Effects the goal runs, itself or as dependencies, sorted.
    pub effects: Vec<String>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub(crate) struct Effect {
    /// The effect's operation label.
    pub name: String,
    /// `true` when it has a `probe:`; the command itself stays out.
    pub probe: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum StructureError {
    TooLarge { limit: u64 },
    NotUtf8,
    Io(String),
    /// A name outside the grammar `[A-Za-z0-9_-]{1,MAX_NAME_LEN}` (or, for
    /// platforms and host patterns, outside the platform grammar).
    BadName { kind: &'static str },
    TooMany { kind: &'static str },
}

impl fmt::Display for StructureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge { limit } => write!(f, "Farmfile is larger than {limit} bytes"),
            Self::NotUtf8 => write!(f, "Farmfile is not valid UTF-8"),
            Self::Io(e) => write!(f, "cannot read Farmfile: {e}"),
            Self::BadName { kind } => write!(
                f,
                "a {kind} name is not allowed in structure output (allowed: ASCII letters, digits, '_' and '-', at most {MAX_NAME_LEN} characters)"
            ),
            Self::TooMany { kind } => write!(f, "more than {MAX_NAMES} {kind} names"),
        }
    }
}

impl std::error::Error for StructureError {}

/// Reads the Farmfile at `path`, refusing anything larger than
/// [`MAX_FARMFILE_BYTES`] without reading it all.
pub(crate) fn read_farmfile(path: &Path) -> Result<(Vec<u8>, String), StructureError> {
    let file = std::fs::File::open(path).map_err(|e| StructureError::Io(e.to_string()))?;
    let len = file.metadata().map_err(|e| StructureError::Io(e.to_string()))?.len();
    if len > MAX_FARMFILE_BYTES {
        return Err(StructureError::TooLarge { limit: MAX_FARMFILE_BYTES });
    }
    // The file may grow after the size check: read at most one byte more.
    let mut bytes = Vec::with_capacity(len as usize);
    file.take(MAX_FARMFILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| StructureError::Io(e.to_string()))?;
    if bytes.len() as u64 > MAX_FARMFILE_BYTES {
        return Err(StructureError::TooLarge { limit: MAX_FARMFILE_BYTES });
    }
    let content = String::from_utf8(bytes.clone()).map_err(|_| StructureError::NotUtf8)?;
    Ok((bytes, content))
}

/// The structure of `plan`, parsed from `bytes`.
pub(crate) fn structure(bytes: &[u8], plan: &ParsedPlan) -> Result<Structure, StructureError> {
    let mut variants = checked_names("variant", plan.variants.iter())?;
    variants.dedup();
    let goals: Vec<Goal> = checked_names("goal", plan.goals.keys())?
        .into_iter()
        .map(|name| {
            let ops = closure(plan, &plan.goals[&name]);
            let requires_host = checked_patterns(ops.iter().flat_map(|op| op.requires_host.iter()))?;
            let mut effects = checked_names("effect", ops.iter().filter(|op| op.effect).map(|op| &op.label))?;
            effects.dedup();
            Ok(Goal { name, requires_host, effects })
        })
        .collect::<Result<_, StructureError>>()?;
    let used: BTreeSet<&str> = goals.iter().flat_map(|g| g.effects.iter().map(String::as_str)).collect();
    let effects = used
        .into_iter()
        .map(|name| Effect {
            name: name.to_string(),
            probe: plan.operations.iter().any(|op| op.label == name && op.probe.is_some()),
        })
        .collect();
    let mut targets = Vec::new();
    for decl in plan.targets.iter().flatten() {
        if targets.len() == MAX_NAMES {
            return Err(StructureError::TooMany { kind: "target" });
        }
        let name = Platform::parse(&decl.name).map_err(|_| StructureError::BadName { kind: "target" })?.to_string();
        targets.push(Target { name, hosts: checked_patterns(decl.hosts.iter())? });
    }
    targets.sort_by(|a, b| a.name.cmp(&b.name));
    let profiles = checked_names("profile", plan.profiles.iter().map(|p| &p.name))?;
    Ok(Structure {
        schema: SCHEMA,
        farmfile_hash: format!("sha256:{}", hex::encode(Sha256::digest(bytes))),
        variants,
        targets,
        goals,
        effects,
        profiles,
        unrecognised: plan.warnings.len(),
    })
}

/// `operations` and everything they depend on.
fn closure<'a>(plan: &'a ParsedPlan, operations: &'a [String]) -> Vec<&'a Operation> {
    let mut ops = Vec::new();
    let mut seen = HashSet::new();
    let mut todo: Vec<&str> = operations.iter().map(String::as_str).collect();
    while let Some(label) = todo.pop() {
        if !seen.insert(label) {
            continue;
        }
        if let Some(op) = plan.operations.iter().find(|op| op.label == label) {
            ops.push(op);
            todo.extend(op.depends.iter().map(String::as_str));
        }
    }
    ops
}

/// Host patterns, checked against the platform grammar and the limits,
/// sorted and without duplicates.
fn checked_patterns<'a>(patterns: impl Iterator<Item = &'a String>) -> Result<Vec<String>, StructureError> {
    let mut out = Vec::new();
    for pattern in patterns {
        if out.len() == MAX_NAMES {
            return Err(StructureError::TooMany { kind: "host pattern" });
        }
        let canonical = HostPattern::parse(pattern).map_err(|_| StructureError::BadName { kind: "host pattern" })?;
        out.push(canonical.to_string());
    }
    out.sort();
    out.dedup();
    Ok(out)
}

/// `names`, checked against the grammar and the limits, sorted.
fn checked_names<'a>(kind: &'static str, names: impl Iterator<Item = &'a String>) -> Result<Vec<String>, StructureError> {
    let mut out = Vec::new();
    for name in names {
        if !is_name(name) {
            return Err(StructureError::BadName { kind });
        }
        if out.len() == MAX_NAMES {
            return Err(StructureError::TooMany { kind });
        }
        out.push(name.clone());
    }
    out.sort();
    Ok(out)
}

fn is_name(name: &str) -> bool {
    (1..=MAX_NAME_LEN).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(content: &str) -> ParsedPlan {
        farm::vendor::parse::parse_plan(content).unwrap()
    }

    const FARMFILE: &str = "version: 1\n\n[variant]\nrelease\ndebug\n\n[goal]\ntest: check\nbuild: compile\n\n\
        [.compile]\nhelp: Compile with the token\nwork: echo $TOKEN\n\n[.check]\nafter: compile\nwork: echo test\n";

    #[test]
    fn names_only_sorted() {
        let s = structure(FARMFILE.as_bytes(), &parse(FARMFILE)).unwrap();
        assert_eq!(s.schema, SCHEMA);
        assert_eq!(s.variants, vec!["debug", "release"]);
        assert_eq!(s.goals, vec![
            Goal { name: "build".into(), requires_host: vec![], effects: vec![] },
            Goal { name: "test".into(), requires_host: vec![], effects: vec![] },
        ]);
        assert!(s.effects.is_empty());
        assert!(s.targets.is_empty());
        assert_eq!(s.unrecognised, 0);
        assert!(s.farmfile_hash.starts_with("sha256:") && s.farmfile_hash.len() == 7 + 64);

        let json = serde_json::to_string(&s).unwrap();
        for leaked in ["Compile with", "TOKEN", "compile", "check", "echo"] {
            assert!(!json.contains(leaked), "{leaked} in {json}");
        }
    }

    /// Schema 2: targets with their host lists, and per goal the
    /// `requires_host:` patterns of every operation it runs.
    #[test]
    fn targets_and_required_hosts() {
        let content = "version: 1\n\n[target]\nmacos-x86_64: macos-aarch64\nwasi-wasm32: macos-*, linux-*\nmacos-aarch64\n\n\
            [goal]\nbuild: build_app\nuniversal: lipo\n\n\
            [.build_app]\nwork: make\n\n\
            [.sign]\nrequires_host: darwin-*\nafter: build_app\nwork: codesign\n\n\
            [.lipo]\nrequires_host: *-aarch64\nafter: sign\nwork: lipo\n";
        let s = structure(content.as_bytes(), &parse(content)).unwrap();
        assert_eq!(s.targets, vec![
            Target { name: "macos-aarch64".into(), hosts: vec![] },
            Target { name: "macos-x86_64".into(), hosts: vec!["macos-aarch64".into()] },
            Target { name: "wasi-wasm32".into(), hosts: vec!["linux-*".into(), "macos-*".into()] },
        ]);
        assert_eq!(s.goals, vec![
            Goal { name: "build".into(), requires_host: vec![], effects: vec![] },
            Goal { name: "universal".into(), requires_host: vec!["*-aarch64".into(), "macos-*".into()], effects: vec![] },
        ]);
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains(r#""schema":5"#) && !json.contains("sign") && !json.contains("lipo\""), "{json}");
    }

    /// Schema 3: the effects each goal runs, and whether they have a probe;
    /// never the probe command or other operations.
    #[test]
    fn effects_per_goal() {
        let content = "version: 1\n\n[goal]\nbuild: b\ndeploy: deploy\npostflight: postflight\n\n\
            [.b]\nwork: make\n\n\
            [effect.deploy]\nafter: b\nwork: ./deploy.sh\nprobe: ./deployed-version.sh\n\n\
            [effect.notify]\nwork: ./notify.sh\n\n\
            [effect.unused]\nwork: ./x.sh\n\n\
            [.postflight]\nafter: deploy, notify\nwork: ./smoke.sh\n";
        let s = structure(content.as_bytes(), &parse(content)).unwrap();
        let effects = |goal: &str| s.goals.iter().find(|g| g.name == goal).unwrap().effects.clone();
        assert_eq!(effects("build"), Vec::<String>::new());
        assert_eq!(effects("deploy"), vec!["deploy"]);
        assert_eq!(effects("postflight"), vec!["deploy", "notify"]);
        assert_eq!(s.effects, vec![
            Effect { name: "deploy".into(), probe: true },
            Effect { name: "notify".into(), probe: false },
        ]);
        let json = serde_json::to_string(&s).unwrap();
        for leaked in ["unused", "deployed-version", "smoke", "deploy.sh"] {
            assert!(!json.contains(leaked), "{leaked} in {json}");
        }
    }

    /// Schema 5: a goal with several operations covers all of them.
    #[test]
    fn goal_lists_cover_every_operation() {
        let content = "version: 3\n\n[goal]\ndeploy: a, b\n\n\
            [effect.a]\nrequires_host: linux-*\nwork: x\n\n\
            [.pre]\nrequires_host: *-aarch64\nwork: x\n\n\
            [effect.b]\nafter: pre\nwork: x\n";
        let s = structure(content.as_bytes(), &parse(content)).unwrap();
        assert_eq!(s.goals, vec![Goal {
            name: "deploy".into(),
            requires_host: vec!["*-aarch64".into(), "linux-*".into()],
            effects: vec!["a".into(), "b".into()],
        }]);
    }

    #[test]
    fn profile_names_only() {
        let content = "version: 2\n\n[profile.production]\nbranches: master\nenv: DEPLOY_URL=https://prod.example.com\n\
            secret: KUBE_TOKEN\n\n[profile.default]\n\n[goal]\ndeploy\n\n[effect.deploy]\nwork: ./deploy.sh\n";
        let s = structure(content.as_bytes(), &parse(content)).unwrap();
        assert_eq!(s.profiles, vec!["default", "production"]);
        let json = serde_json::to_string(&s).unwrap();
        for leaked in ["master", "DEPLOY_URL", "prod.example.com", "KUBE_TOKEN"] {
            assert!(!json.contains(leaked), "{leaked} in {json}");
        }
    }

    #[test]
    fn skipped_content_is_counted_not_quoted() {
        let content = "version: 1\n\n[secrets]\nTOKEN: vault://x\n\n[.build]\nwork: echo\ntimeout: 5m\n";
        let s = structure(content.as_bytes(), &parse(content)).unwrap();
        assert_eq!(s.unrecognised, 2);
        let json = serde_json::to_string(&s).unwrap();
        assert!(!json.contains("secrets") && !json.contains("vault") && !json.contains("timeout"), "{json}");
    }

    #[test]
    fn name_grammar_and_limits() {
        assert!(is_name("build-all_2"));
        assert!(!is_name(""));
        assert!(!is_name("bü1d"));
        assert!(!is_name(&"a".repeat(MAX_NAME_LEN + 1)));
        assert!(is_name(&"a".repeat(MAX_NAME_LEN)));

        let unicode = "version: 1\n\n[goal]\nbüild: x\n\n[.x]\nwork: echo\n";
        assert_eq!(
            structure(unicode.as_bytes(), &parse(unicode)),
            Err(StructureError::BadName { kind: "goal" })
        );

        let many: Vec<String> = (0..=MAX_NAMES).map(|i| format!("v{i}")).collect();
        assert_eq!(checked_names("variant", many.iter()), Err(StructureError::TooMany { kind: "variant" }));
    }

    /// Inputs at the size limit parse in bounded time (no super-linear
    /// blow-up on long lines, many sections or many skipped parts).
    #[test]
    fn worst_case_inputs_parse_quickly() {
        let max = MAX_FARMFILE_BYTES as usize;
        let fill = |head: &str, unit: &str| {
            let mut s = String::from(head);
            while s.len() + unit.len() <= max {
                s.push_str(unit);
            }
            s
        };
        let cases = [
            ("long line", fill("version: 1\n[.a]\nwork: echo ", "x")),
            ("many operations", fill("version: 1\n", "[.o]\nwork: e\n")),
            ("many unknown sections", fill("version: 1\n", "[x]\ny\n")),
            ("many unknown fields", fill("version: 1\n[.a]\nwork: e\n", "q: 1\n")),
            ("many variants", fill("version: 1\n[variant]\n", "v\n")),
            ("deep after chain", {
                let mut s = String::from("version: 1\n");
                let mut i = 0;
                while s.len() < max - 64 {
                    s.push_str(&format!("[.o{}]\nafter: o{}\nwork: e\n", i + 1, i));
                    i += 1;
                }
                s.push_str("[.o0]\nwork: e\n");
                s
            }),
            ("unterminated", fill("version: 1\n[.a]\nwork:\n", "    \\\n")),
        ];
        for (name, input) in cases {
            assert!(input.len() <= max, "{name}");
            let start = std::time::Instant::now();
            let _ = farm::vendor::parse::parse_plan(&input);
            let took = start.elapsed();
            assert!(took < std::time::Duration::from_secs(2), "{name}: {took:?}");
        }
    }

    #[test]
    fn size_is_checked_before_reading() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Farmfile");
        std::fs::write(&path, vec![b'#'; MAX_FARMFILE_BYTES as usize + 1]).unwrap();
        assert_eq!(read_farmfile(&path), Err(StructureError::TooLarge { limit: MAX_FARMFILE_BYTES }));

        std::fs::write(&path, [0xff, 0xfe]).unwrap();
        assert_eq!(read_farmfile(&path), Err(StructureError::NotUtf8));

        std::fs::write(&path, FARMFILE).unwrap();
        let (bytes, content) = read_farmfile(&path).unwrap();
        assert_eq!((bytes.as_slice(), content.as_str()), (FARMFILE.as_bytes(), FARMFILE));
    }
}
