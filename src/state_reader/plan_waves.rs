//! Execution waves from the `wave:` frontmatter of each `*-PLAN.md`, the authoritative record:
//! `waves.json` exists only under GSD 1.8.0's orchestration backend.

use super::disk_status::leading_frontmatter_scalar;

/// `None` collects plans without a readable wave number; it is not a wave, so parallelism counts
/// must exclude it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanWave {
    pub wave: Option<u32>,
    pub plans: Vec<String>,
}

impl PlanWave {
    /// The stored wave number, never a position: waves 1 and 3 must not render as 1 and 2.
    pub fn label(&self) -> String {
        match self.wave {
            Some(n) => format!("w{n}"),
            None => "w?".to_string(),
        }
    }
}

/// Uses [`leading_frontmatter_scalar`]: a nested `wave:` is a different key. Anything unreadable is
/// `None`.
pub fn plan_wave_number(content: &str) -> Option<u32> {
    leading_frontmatter_scalar(content, "wave")?
        .parse::<u32>()
        .ok()
}

/// Numbered waves ascending, then one unknown bucket; empty when no plan has a number. Sorted, so
/// directory order cannot flap the unchanged-state suppression.
pub fn group_into_waves(entries: Vec<(String, Option<u32>)>) -> Vec<PlanWave> {
    let mut numbered: std::collections::BTreeMap<u32, Vec<String>> =
        std::collections::BTreeMap::new();
    let mut unnumbered: Vec<String> = Vec::new();
    for (id, wave) in entries {
        match wave {
            Some(n) => numbered.entry(n).or_default().push(id),
            None => unnumbered.push(id),
        }
    }
    if numbered.is_empty() {
        return Vec::new();
    }
    let mut waves: Vec<PlanWave> = numbered
        .into_iter()
        .map(|(wave, mut plans)| {
            plans.sort();
            PlanWave {
                wave: Some(wave),
                plans,
            }
        })
        .collect();
    if !unnumbered.is_empty() {
        unnumbered.sort();
        waves.push(PlanWave {
            wave: None,
            plans: unnumbered,
        });
    }
    waves
}

/// `waves.json` (GSD 1.8.0), read once per refresh so rendering does no I/O. Labels and ids are
/// third-party text: render through `shown()`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WavesManifest {
    pub waves: Vec<ManifestWave>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestWave {
    /// The manifest's own wave id (`"w1"`), its numeric `wave`, or `wave N`
    /// (1-based position) when it carries neither.
    pub label: String,
    /// The wave's plans that carry an id; a plan entry with no id says nothing
    /// a row could show and is dropped.
    pub plans: Vec<ManifestPlan>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestPlan {
    pub id: String,
    /// How many files the manifest says the plan modifies.
    pub files: usize,
}

/// Lenient: unknown fields are ignored, missing ones default.
#[derive(Debug, serde::Deserialize)]
struct RawManifest {
    #[serde(default)]
    waves: Vec<RawWave>,
}

#[derive(Debug, serde::Deserialize)]
struct RawWave {
    /// Wave identifier — usually a string id (`"w1"`) but tolerated as a number too.
    #[serde(default)]
    id: Option<serde_json::Value>,
    /// Alternate wave key some manifests use instead of `id`.
    #[serde(default)]
    wave: Option<serde_json::Value>,
    #[serde(default)]
    plans: Vec<RawPlan>,
}

#[derive(Debug, serde::Deserialize)]
struct RawPlan {
    #[serde(default)]
    id: Option<String>,
    /// Alternate plan-identifier key.
    #[serde(default)]
    plan: Option<String>,
    #[serde(default)]
    files_modified: Vec<String>,
}

impl RawWave {
    fn label(&self, index: usize) -> String {
        match self.id.as_ref().or(self.wave.as_ref()) {
            Some(serde_json::Value::String(s)) if !s.is_empty() => s.clone(),
            Some(serde_json::Value::Null) | None => format!("wave {}", index + 1),
            Some(other) => other.to_string(),
        }
    }
}

impl RawPlan {
    fn label(&self) -> Option<String> {
        self.id
            .clone()
            .or_else(|| self.plan.clone())
            .filter(|s| !s.is_empty())
    }
}

/// `None` on unparsable input: the scan records nothing.
pub fn parse_waves_manifest(raw: &str) -> Option<WavesManifest> {
    let parsed = serde_json::from_str::<RawManifest>(raw).ok()?;
    Some(WavesManifest {
        waves: parsed
            .waves
            .iter()
            .enumerate()
            .map(|(index, wave)| ManifestWave {
                label: wave.label(index),
                plans: wave
                    .plans
                    .iter()
                    .filter_map(|p| {
                        p.label().map(|id| ManifestPlan {
                            id,
                            files: p.files_modified.len(),
                        })
                    })
                    .collect(),
            })
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::super::disk_status::infer_disk_status;
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    fn plan_file(wave: &str) -> String {
        format!("---\nphase: 5\nplan: 01\nwave: {wave}\n---\n\nbody\n")
    }

    #[test]
    fn test_plan_waves_end_to_end_from_frontmatter_without_a_manifest() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("05-01-alpha-PLAN.md"), plan_file("1")).unwrap();
        fs::write(dir.path().join("05-02-beta-PLAN.md"), plan_file("2")).unwrap();
        assert!(!dir.path().join("waves.json").exists());

        let inf = infer_disk_status(dir.path());
        assert_eq!(
            inf.plan_waves,
            vec![
                PlanWave {
                    wave: Some(1),
                    plans: vec!["05-01-alpha".to_string()],
                },
                PlanWave {
                    wave: Some(2),
                    plans: vec!["05-02-beta".to_string()],
                },
            ]
        );
    }

    #[test]
    fn test_plan_waves_label_uses_the_stored_number() {
        assert_eq!(
            PlanWave {
                wave: Some(3),
                plans: vec![],
            }
            .label(),
            "w3"
        );
    }

    #[test]
    fn test_plan_waves_absent_everywhere_group_into_nothing() {
        // A project that records no waves draws no wave section.
        let grouped = group_into_waves(vec![
            ("05-01".to_string(), None),
            ("05-02".to_string(), None),
        ]);
        assert_eq!(grouped, Vec::new());
    }

    #[test]
    fn test_plan_waves_unnumbered_plans_collect_into_one_trailing_bucket() {
        let grouped = group_into_waves(vec![
            ("05-03".to_string(), None),
            ("05-01".to_string(), Some(1)),
            ("05-04".to_string(), None),
            ("05-02".to_string(), Some(2)),
        ]);
        assert_eq!(
            grouped,
            vec![
                PlanWave {
                    wave: Some(1),
                    plans: vec!["05-01".to_string()],
                },
                PlanWave {
                    wave: Some(2),
                    plans: vec!["05-02".to_string()],
                },
                PlanWave {
                    wave: None,
                    plans: vec!["05-03".to_string(), "05-04".to_string()],
                },
            ]
        );
        assert_eq!(grouped[2].label(), "w?");
    }

    #[test]
    fn test_plan_waves_non_contiguous_numbers_keep_their_own_labels() {
        // Waves 1 and 3 must never render as 1 and 2: the label is the stored
        // number, not the entry's position.
        let grouped = group_into_waves(vec![
            ("05-02".to_string(), Some(3)),
            ("05-01".to_string(), Some(1)),
        ]);
        let labels: Vec<String> = grouped.iter().map(PlanWave::label).collect();
        assert_eq!(labels, vec!["w1".to_string(), "w3".to_string()]);
    }

    #[test]
    fn test_plan_waves_within_a_wave_are_sorted_whatever_order_the_scan_gave() {
        let forward = group_into_waves(vec![
            ("05-01".to_string(), Some(1)),
            ("05-02".to_string(), Some(1)),
        ]);
        let reversed = group_into_waves(vec![
            ("05-02".to_string(), Some(1)),
            ("05-01".to_string(), Some(1)),
        ]);
        assert_eq!(forward, reversed);
        assert_eq!(
            forward[0].plans,
            vec!["05-01".to_string(), "05-02".to_string()]
        );
    }

    #[test]
    fn test_plan_waves_reject_values_that_are_not_a_wave_number() {
        assert_eq!(plan_wave_number(&plan_file("2")), Some(2));
        assert_eq!(plan_wave_number(&plan_file("not-a-number")), None);
        assert_eq!(plan_wave_number(&plan_file("-1")), None);
        assert_eq!(plan_wave_number(&plan_file("")), None);
        assert_eq!(plan_wave_number(&plan_file("99999999999999999999")), None);
        for commented_or_quoted in ["2 # c", "\"2\"", "'2' # c"] {
            let content = plan_file(commented_or_quoted);
            assert_eq!(plan_wave_number(&content), Some(2), "{commented_or_quoted}");
        }
        assert_eq!(plan_wave_number(&plan_file("# c")), None);
        assert_eq!(plan_wave_number("---\nphase: 5\n---\n"), None);
        assert_eq!(plan_wave_number(""), None);
    }

    #[test]
    fn test_plan_waves_inherit_the_frontmatter_anchoring_rules() {
        // A nested key is a different key ...
        assert_eq!(plan_wave_number("---\nexecution:\n  wave: 2\n---\n"), None);
        // ... and nothing below the closing marker is frontmatter at all.
        assert_eq!(plan_wave_number("---\nphase: 5\n---\nwave: 2\n"), None);
        // ... and a file that does not open with the block marker has none.
        assert_eq!(plan_wave_number("# Title\n---\nwave: 2\n---\n"), None);
    }

    #[test]
    fn test_plan_waves_skip_a_superseded_plan_exactly_as_plan_count_does() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("05-01-alpha-PLAN.md"), plan_file("1")).unwrap();
        fs::write(
            dir.path().join("05-02-beta-PLAN.md"),
            "---\nstatus: superseded\nwave: 2\n---\n",
        )
        .unwrap();

        let inf = infer_disk_status(dir.path());
        assert_eq!(inf.plan_count, 1);
        assert_eq!(
            inf.plan_waves,
            vec![PlanWave {
                wave: Some(1),
                plans: vec!["05-01-alpha".to_string()],
            }]
        );
    }

    #[test]
    fn test_plan_waves_are_empty_for_a_phase_whose_plans_record_none() {
        let dir = tempdir().unwrap();
        fs::write(
            dir.path().join("05-01-alpha-PLAN.md"),
            "---\nphase: 5\n---\n",
        )
        .unwrap();
        fs::write(dir.path().join("05-02-beta-PLAN.md"), "no frontmatter here").unwrap();

        let inf = infer_disk_status(dir.path());
        assert_eq!(inf.plan_count, 2);
        assert!(inf.plan_waves.is_empty());
    }

    #[test]
    fn test_parse_waves_manifest_two_waves() {
        let raw = r#"{
            "waves": [
                {
                    "id": "w1",
                    "plans": [
                        { "id": "p1", "files_modified": ["src/foo.rs"] },
                        { "id": "p2", "files_modified": ["src/bar.rs"] }
                    ]
                },
                {
                    "id": "w2",
                    "plans": [
                        { "id": "p3", "files_modified": ["src/baz.rs", "src/qux.rs"] }
                    ]
                }
            ]
        }"#;
        let manifest = parse_waves_manifest(raw).expect("valid manifest parses");
        assert_eq!(manifest.waves.len(), 2);
        assert_eq!(manifest.waves[0].label, "w1");
        assert_eq!(manifest.waves[0].plans.len(), 2);
        assert_eq!(
            manifest.waves[0].plans[0],
            ManifestPlan {
                id: "p1".to_string(),
                files: 1
            }
        );
        assert_eq!(manifest.waves[1].label, "w2");
        assert_eq!(manifest.waves[1].plans[0].files, 2);
    }

    #[test]
    fn test_parse_waves_manifest_garbage_is_none() {
        assert!(parse_waves_manifest("not json at all").is_none());
        assert!(parse_waves_manifest("{ oops ]").is_none());
    }

    #[test]
    fn test_parse_waves_manifest_lenient_defaults() {
        // Numeric wave id and missing plan ids are tolerated.
        let raw = r#"{ "waves": [ { "wave": 1, "plans": [ { "files_modified": [] } ] }, { "plans": [ { "plan": "p9" } ] } ] }"#;
        let manifest = parse_waves_manifest(raw).expect("lenient parse");
        assert_eq!(manifest.waves.len(), 2);
        assert_eq!(manifest.waves[0].label, "1");
        // A plan with no id says nothing a row could show, and is dropped.
        assert!(manifest.waves[0].plans.is_empty());
        // No id and no wave: the 1-based position; `plan` is the alternate key.
        assert_eq!(manifest.waves[1].label, "wave 2");
        assert_eq!(manifest.waves[1].plans[0].id, "p9");

        // Empty object → empty waves, still Some (the scan keeps only non-empty).
        let empty = parse_waves_manifest("{}").expect("empty object parses");
        assert!(empty.waves.is_empty());
    }
}
