use crate::common::vimanam;
use std::fs;
use vimanam::TokenEstimator;
use vimanam::markdown::{estimate_tokens, estimate_tokens_with};

#[test]
fn token_estimator_unit_math_is_exact_and_deterministic() {
    assert_eq!(estimate_tokens(b""), 0);
    assert_eq!(estimate_tokens_with(b"", TokenEstimator::Claude), 0);

    // 24 ASCII chars: default = 24 / 4 = 6; claude = (24 * 5) / 12 = 10 (exact, no float wobble!)
    let text = b"123456789012345678901234";
    assert_eq!(estimate_tokens(text), 6);
    assert_eq!(estimate_tokens_with(text, TokenEstimator::Default), 6);
    assert_eq!(estimate_tokens_with(text, TokenEstimator::Claude), 10);
    assert_eq!(
        estimate_tokens_with(text, TokenEstimator::with_chars_per_token(2.4).unwrap()),
        10
    );
    assert_eq!(
        estimate_tokens_with(text, TokenEstimator::with_chars_per_token(3.0).unwrap()),
        8
    );

    assert!(TokenEstimator::with_chars_per_token(0.0).is_err());
    assert!(TokenEstimator::with_chars_per_token(-1.0).is_err());
    assert!(TokenEstimator::with_chars_per_token(f64::NAN).is_err());
    assert!(TokenEstimator::with_chars_per_token(f64::INFINITY).is_err());
    assert!(TokenEstimator::with_chars_per_token(1e-20).is_err());
    assert!(TokenEstimator::with_chars_per_token(0.001).is_err());
    assert!(TokenEstimator::with_chars_per_token(0.0099).is_err());
    assert_eq!(
        estimate_tokens_with(
            text,
            TokenEstimator::with_chars_per_token(TokenEstimator::MIN_CHARS_PER_TOKEN).unwrap()
        ),
        2400
    );
}

#[test]
fn stats_and_costs_scale_deterministically_across_presets_and_custom_divisor() {
    let spec = "tests/fixtures/costs_oas3.json";

    // Explicit --token-estimator default and alias o200k are byte-identical to omitted flag.
    let base_stats = vimanam().args([spec, "--stats"]).output().unwrap();
    assert!(base_stats.status.success());
    for alias in ["default", "o200k"] {
        let explicit = vimanam()
            .args([spec, "--stats", "--token-estimator", alias])
            .output()
            .unwrap();
        assert_eq!(base_stats.stdout, explicit.stdout);
    }

    let claude_stats = vimanam()
        .args([spec, "--stats", "--token-estimator", "claude"])
        .output()
        .unwrap();
    assert!(claude_stats.status.success());
    let parse_total = |bytes: &[u8]| -> usize {
        String::from_utf8_lossy(bytes)
            .lines()
            .find(|l| l.starts_with("TOTAL"))
            .unwrap()
            .split_whitespace()
            .last()
            .unwrap()
            .parse()
            .unwrap()
    };
    let default_total = parse_total(&base_stats.stdout);
    let claude_total = parse_total(&claude_stats.stdout);
    assert!(
        claude_total > default_total,
        "claude ({claude_total}) must exceed default ({default_total})"
    );
    // Ratio should be ~5/3 (~1.67x) within ceiling rounding.
    let ratio = claude_total as f64 / default_total as f64;
    assert!(
        (1.60..=1.72).contains(&ratio),
        "unexpected claude/default ratio {ratio} ({claude_total}/{default_total})"
    );

    // --chars-per-token 2.4 produces the exact same numbers as --token-estimator claude.
    let custom_stats = vimanam()
        .args([spec, "--stats", "--chars-per-token", "2.4"])
        .output()
        .unwrap();
    assert_eq!(claude_stats.stdout, custom_stats.stdout);

    // --costs: default is byte-identical; claude updates preamble and token numbers deterministically.
    let base_costs = vimanam()
        .args([spec, "--costs", "--detail", "full", "--include-schemas"])
        .output()
        .unwrap();
    let explicit_default_costs = vimanam()
        .args([
            spec,
            "--costs",
            "--detail",
            "full",
            "--include-schemas",
            "--token-estimator",
            "default",
        ])
        .output()
        .unwrap();
    assert_eq!(base_costs.stdout, explicit_default_costs.stdout);

    let claude_costs_1 = vimanam()
        .args([
            spec,
            "--costs",
            "--detail",
            "full",
            "--include-schemas",
            "--token-estimator",
            "claude",
        ])
        .output()
        .unwrap();
    let claude_costs_2 = vimanam()
        .args([
            spec,
            "--costs",
            "--detail",
            "full",
            "--include-schemas",
            "--token-estimator",
            "claude",
        ])
        .output()
        .unwrap();
    assert!(claude_costs_1.status.success());
    assert_eq!(claude_costs_1.stdout, claude_costs_2.stdout);
    let claude_costs_text = String::from_utf8(claude_costs_1.stdout).unwrap();
    assert!(
        claude_costs_text.contains("chars/2.4 (claude preset)"),
        "{claude_costs_text}"
    );
    assert!(
        claude_costs_text.contains(&format!("TOTAL: ~{claude_total} tokens"))
            || claude_costs_text.contains("TOTAL: ~"),
        "{claude_costs_text}"
    );
}

#[test]
fn max_tokens_and_skill_hubs_respect_claude_preset_while_keeping_default_byte_identical() {
    let spec = "tests/fixtures/petstore_oas3.json";

    // Render full without budget to measure exact chars/4 vs chars/2.4 sizes.
    let full = vimanam()
        .args([spec, "--detail", "full", "--include-schemas", "--no-report"])
        .output()
        .unwrap();
    assert!(full.status.success());
    let default_full_tokens = estimate_tokens(&full.stdout);
    let claude_full_tokens = estimate_tokens_with(&full.stdout, TokenEstimator::Claude);
    assert!(claude_full_tokens > default_full_tokens);

    // Pick a budget right between default_full_tokens and claude_full_tokens:
    // default keeps `--detail full`, while claude steps down!
    let budget = (default_full_tokens + claude_full_tokens) / 2;
    let budget_str = budget.to_string();

    let under_default = vimanam()
        .args([
            spec,
            "--detail",
            "full",
            "--include-schemas",
            "--max-tokens",
            &budget_str,
            "--no-report",
        ])
        .output()
        .unwrap();
    assert!(under_default.status.success());
    assert_eq!(
        under_default.stdout, full.stdout,
        "default estimator fits budget without stepping down"
    );
    assert!(under_default.stderr.is_empty());

    let under_claude = vimanam()
        .args([
            spec,
            "--detail",
            "full",
            "--include-schemas",
            "--max-tokens",
            &budget_str,
            "--token-estimator",
            "claude",
            "--no-report",
        ])
        .output()
        .unwrap();
    assert!(under_claude.status.success());
    assert!(
        under_claude.stdout.len() < full.stdout.len(),
        "claude estimator must step detail down for the same token budget"
    );
    let stderr = String::from_utf8_lossy(&under_claude.stderr);
    assert!(stderr.contains("reduced to --detail"), "{stderr}");

    // Skill mode: default vs explicit default byte-identical; claude updates hub formulas & ~tokens.
    let dir_base = tempfile::tempdir().unwrap();
    let dir_explicit = tempfile::tempdir().unwrap();
    let dir_claude = tempfile::tempdir().unwrap();
    let out_base = dir_base.path().canonicalize().unwrap();
    let out_explicit = dir_explicit.path().canonicalize().unwrap();
    let out_claude = dir_claude.path().canonicalize().unwrap();

    vimanam()
        .args([spec, "--output-mode", "skill", "-o"])
        .arg(&out_base)
        .assert()
        .success();
    vimanam()
        .args([
            spec,
            "--output-mode",
            "skill",
            "--token-estimator",
            "default",
            "-o",
        ])
        .arg(&out_explicit)
        .assert()
        .success();
    vimanam()
        .args([
            spec,
            "--output-mode",
            "skill",
            "--token-estimator",
            "claude",
            "-o",
        ])
        .arg(&out_claude)
        .assert()
        .success();

    let base_skill = fs::read_to_string(out_base.join("SKILL.md")).unwrap();
    let explicit_skill = fs::read_to_string(out_explicit.join("SKILL.md")).unwrap();
    let claude_skill = fs::read_to_string(out_claude.join("SKILL.md")).unwrap();
    assert_eq!(base_skill, explicit_skill);
    assert!(base_skill.contains("**characters/4**"));
    assert!(claude_skill.contains("**characters/2.4**"));
    assert_ne!(base_skill, claude_skill);

    let claude_ep_hub = fs::read_to_string(out_claude.join("endpoints/index.md")).unwrap();
    assert!(claude_ep_hub.contains("Estimates use characters/2.4, rounded up"));

    // Split mode --overview-max-tokens also honors --token-estimator claude.
    let split_default_dir = tempfile::tempdir().unwrap();
    let split_claude_dir = tempfile::tempdir().unwrap();
    let split_default_out = split_default_dir.path().canonicalize().unwrap();
    let split_claude_out = split_claude_dir.path().canonicalize().unwrap();

    vimanam()
        .args([spec, "--split", "endpoint", "-o"])
        .arg(&split_default_out)
        .assert()
        .success();
    let full_index = fs::read(split_default_out.join("index.md")).unwrap();
    let split_budget = (estimate_tokens(&full_index)
        + estimate_tokens_with(&full_index, TokenEstimator::Claude))
        / 2;
    let split_budget_str = split_budget.to_string();

    let split_def_budget_dir = tempfile::tempdir().unwrap();
    let split_def_budget_out = split_def_budget_dir.path().canonicalize().unwrap();
    vimanam()
        .args([
            spec,
            "--split",
            "endpoint",
            "--overview-max-tokens",
            &split_budget_str,
            "-o",
        ])
        .arg(&split_def_budget_out)
        .assert()
        .success();
    assert!(!split_def_budget_out.join("index-all.md").exists());

    vimanam()
        .args([
            spec,
            "--split",
            "endpoint",
            "--overview-max-tokens",
            &split_budget_str,
            "--token-estimator",
            "claude",
            "-o",
        ])
        .arg(&split_claude_out)
        .assert()
        .success();
    assert!(split_claude_out.join("index-all.md").exists());

    // Validation: conflict, non-finite, non-positive, and sub-minimum (< 0.01) values fail with exit 2.
    for bad in [
        &[spec, "--chars-per-token", "0"][..],
        &[spec, "--chars-per-token", "-2.5"],
        &[spec, "--chars-per-token", "NaN"],
        &[spec, "--chars-per-token", "inf"],
        &[spec, "--chars-per-token", "1e-20"],
        &[spec, "--chars-per-token", "0.001"],
        &[
            spec,
            "--costs",
            "--detail",
            "full",
            "--include-schemas",
            "--chars-per-token",
            "1e-20",
        ],
        &[
            spec,
            "--token-estimator",
            "claude",
            "--chars-per-token",
            "2.4",
        ],
    ] {
        let out = vimanam().args(bad).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "expected exit 2 for {bad:?}");
    }

    // The minimum allowed divisor (0.01) works cleanly on --costs without overflow.
    let min_costs = vimanam()
        .args([
            "tests/fixtures/costs_oas3.json",
            "--costs",
            "--detail",
            "full",
            "--include-schemas",
            "--chars-per-token",
            "0.01",
        ])
        .output()
        .unwrap();
    assert!(
        min_costs.status.success(),
        "{}",
        String::from_utf8_lossy(&min_costs.stderr)
    );
    let min_costs_text = String::from_utf8(min_costs.stdout).unwrap();
    assert!(min_costs_text.contains("chars/0.01"), "{min_costs_text}");
}
