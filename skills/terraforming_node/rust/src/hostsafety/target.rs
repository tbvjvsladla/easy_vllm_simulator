//! The kill-target predicate the three watchdogs share (`mem_watchdog`, the ETA watchdog `blackbox_watchdog mem` and the
//! thermal watchdog `blackbox_watchdog thermal`): which running containers a trip kills.
//!
//! A trip runs `docker kill` on every match, so a container that matches by accident is killed with the serving. The
//! image is therefore reduced to its repository name (the registry and organisation path are dropped) before it is
//! looked at: the measurement tool's official image `ghcr.io/vllm-project/guidellm` carries the word only in its
//! organisation, and it must survive a trip. The container name is looked at as it is (`vllm_trial01`). The image
//! match has to stay: serving containers without the word in their name (`mn-hy3-master`) are found by it.
//!
//! One function serves the three daemons; [`TARGET_CASES`] is the table the contract test and the policy predicate of
//! `HOST_SAFETY_LAYERED_DEFENSE.C1` hold it to.

/// The filter that selects containers by [`bb_target_match`] instead of by name.
pub const DEFAULT_FILTER: &str = "@vllm";

/// Whether a running container with this image and these names is a kill target.
pub fn bb_target_match(image: &str, names: &str) -> bool {
    if names
        .trim_start_matches('/')
        .starts_with("buildx_buildkit_")
    {
        return false;
    }
    let repo = image.rsplit('/').next().unwrap_or(image).to_lowercase();
    repo.contains("vllm") || names.to_lowercase().contains("vllm")
}

/// (label, image, names, is a target). The negative controls are the measurement tool and an unrelated base image; the
/// image literals are a closed list on purpose (a changed benchmark image turns this table red first).
// HOST_SAFETY_LAYERED_DEFENSE.C1 matches the rows of this table.
#[rustfmt::skip]
pub const TARGET_CASES: [(&str, &str, &str, bool); 8] = [
    ("serve_image_local_build", "easy-vllm:0.19.1-cu130-aarch64-wheel", "vllm-serve-container", true),
    ("serve_image_name_without_vllm", "easy-vllm:0.27.1-cu133-aarch64-source", "mn-hy3-master", true),
    ("serve_image_upstream", "vllm/vllm-openai:latest", "openai-server", true),
    ("serve_name_only", "ubuntu:24.04", "vllm_trial01", true),
    ("case_insensitive", "EASY-VLLM:0.19.1", "SERVE", true),
    ("measurement_tool_tag", "ghcr.io/vllm-project/guidellm:latest", "guidellm-bench", false),
    ("measurement_tool_digest", "ghcr.io/vllm-project/guidellm@sha256:00ff", "guidellm-bench", false),
    ("unrelated_base_image", "nvcr.io/nvidia/pytorch:25.08-py3", "build-helper", false),
];

#[test]
fn excludes_buildx_builders() {
    assert!(!bb_target_match("easy-vllm:dev", "buildx_buildkit_vllm0"));
    assert!(bb_target_match("easy-vllm:dev", "server"));
}
