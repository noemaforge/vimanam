#!/usr/bin/env python3
"""Compare generated evaluation contexts offline using previously captured routes."""

import argparse
import hashlib
import json
import runpy
import subprocess
from pathlib import Path


def digest(value: str) -> str:
    return hashlib.sha256(value.encode("utf-8")).hexdigest()


def replay(run_trial, binary, task, trial):
    replies = [trial["route_choice"]]
    if trial["followup_used"]:
        replies.append({"fetch_schemas": trial["followup_schemas"]})
    replies.append(trial["answer"])
    remaining = iter(replies)

    def model_call(model, prompt, system_prompt, *, nonce):
        return {
            "model": model,
            "result": json.dumps(next(remaining)),
            **dict.fromkeys([
                "api_input_tokens", "api_output_tokens", "duration_api_ms", "wall_ms", "cost_usd",
                "uncached_input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens",
            ], 0),
        }

    result = run_trial(binary, trial["model"], task, trial["nonce"], model_call=model_call)
    for key in ("route_target_matched", "routed_cmd_ok", "followup_used", "followup_schemas",
                "answer_coverage", "checks"):
        if result[key] != trial[key]:
            raise ValueError(f"{task['id']}: {binary} differs from stored trial for {key}")
    if len(result["_replay"]) != len(replies):
        raise ValueError(f"{task['id']}: {binary} generated an unexpected number of prompts")
    return result["_replay"], result["total_context_bpe_o200k"]


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--baseline", type=Path, required=True)
    ap.add_argument("--candidate", type=Path, required=True)
    ap.add_argument("--corpus", type=Path, required=True)
    ap.add_argument("--replay", type=Path, action="append", required=True, help="stored LLM eval capture")
    ap.add_argument("--output", type=Path, required=True)
    args = ap.parse_args()

    eval_script = Path(__file__).with_name("eval-context-accuracy.py")
    evaluate = runpy.run_path(str(eval_script))
    baseline, candidate, corpus = args.baseline.resolve(), args.candidate.resolve(), args.corpus.resolve()
    build_tasks = evaluate["build_tasks"]
    run_trial = evaluate["run_routed_e2e_trial"]
    old_tasks = {task["id"]: task for task in build_tasks(str(baseline), corpus)}
    new_tasks = {task["id"]: task for task in build_tasks(str(candidate), corpus)}
    contexts = []
    entry_spec_hashes = {}
    for task_id, old in old_tasks.items():
        new = new_tasks[task_id]
        spec = Path(old["spec_path"])
        root = corpus if spec.is_relative_to(corpus) else evaluate["REPO"]
        entry_spec_hashes[str(spec.relative_to(root))] = hashlib.sha256(spec.read_bytes()).hexdigest()
        row = {"task": task_id, "sha256": {}}
        for key in ("summary", "fixed_slice", "oracle_slice", "raw_spec"):
            if old[key] != new[key]:
                raise ValueError(f"{task_id}: {key} differs between binaries")
            row["sha256"][key] = digest(new[key])
        contexts.append(row)

    replays = []
    for path in args.replay:
        history = json.loads(path.read_text())
        # The historical manifest lists task entry files. Imports come from the
        # pinned checkout and fixtures, with both binaries consuming the same files.
        if entry_spec_hashes != history["meta"]["corpus_sha256"]:
            raise ValueError(f"{path}: entry spec hashes do not match the stored evaluation")
        trials = []
        for record in history["tasks"]:
            task_id = record["id"]
            for number, trial in enumerate(record["conditions"]["routed_e2e"]["trial_details"], 1):
                old_prompts, old_tokens = replay(run_trial, str(baseline), old_tasks[task_id], trial)
                new_prompts, new_tokens = replay(run_trial, str(candidate), new_tasks[task_id], trial)
                if old_prompts != new_prompts or old_tokens != new_tokens:
                    raise ValueError(f"{path}: {task_id} trial {number} generated different prompts")
                trials.append({
                    "task": task_id,
                    "trial": number,
                    "turn_sha256": [digest(json.dumps(turn)) for turn in new_prompts],
                    "context_bpe_o200k": new_tokens,
                })
        replays.append({"evaluation": path.name, "trials": trials})

    result = {
        "baseline": subprocess.check_output([str(baseline), "--version"], text=True).strip(),
        "candidate": subprocess.check_output([str(candidate), "--version"], text=True).strip(),
        "entry_spec_sha256": entry_spec_hashes,
        "identical_contexts": contexts,
        "identical_routed_prompts": replays,
    }
    args.output.write_text(json.dumps(result, indent=2) + "\n")
    print(f"Matched {len(contexts)} tasks and {sum(len(row['trials']) for row in replays)} routed trials.")


if __name__ == "__main__":
    main()
